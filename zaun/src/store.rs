//! What survives a restart, under `<dir>/zaun/<community>/`: the member key and, for an owner,
//! the community root key (both mode 0600, never overwritten), and `state.json`, which holds no
//! secret: the host, the SimpleX friend id, the binding and the stream cursors.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zaun_community_protocol::crypto::{SECRET_KEY_LEN, SecretKey};
use zaun_community_protocol::ids::{ChannelId, CommunityId, HostId, MemberId};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// One community's saved state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub(crate) community_id: CommunityId,
    pub(crate) host_id: HostId,
    pub(crate) friend: i64,
    pub(crate) member_id: MemberId,
    pub(crate) member_seq: u64,
    pub(crate) channel_seqs: Vec<(ChannelId, u64)>,
}

/// The `zaun/` directory of a client.
#[derive(Debug, Clone)]
pub(crate) struct Store {
    root: PathBuf,
}

fn store_err(path: &Path, e: impl std::fmt::Display) -> Error {
    Error::Store(format!("{}: {e}", path.display()))
}

impl Store {
    pub(crate) fn new(dir: &Path) -> Self {
        Self {
            root: dir.join("zaun"),
        }
    }

    fn dir(&self, community: &CommunityId) -> PathBuf {
        self.root.join(community.to_b64())
    }

    fn make_dir(&self, community: &CommunityId) -> Result<PathBuf> {
        let dir = self.dir(community);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| store_err(&dir, e))?;
        Ok(dir)
    }

    /// Writes a new key file (`member.key` or `root.key`); an existing one is never replaced.
    pub(crate) fn create_key(
        &self,
        community: &CommunityId,
        name: &str,
        key: &SecretKey,
    ) -> Result<()> {
        let path = self.make_dir(community)?.join(name);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| store_err(&path, e))?;
        file.write_all(key.expose_secret())
            .and_then(|()| file.sync_all())
            .map_err(|e| store_err(&path, e))
    }

    /// Reads a key file, refusing one that group or others can read.
    pub(crate) fn load_key(&self, community: &CommunityId, name: &str) -> Result<SecretKey> {
        let path = self.dir(community).join(name);
        let mut file = fs::File::open(&path).map_err(|e| store_err(&path, e))?;
        let mode = file
            .metadata()
            .map_err(|e| store_err(&path, e))?
            .permissions()
            .mode();
        if mode & 0o077 != 0 {
            return Err(store_err(
                &path,
                format!("mode {:o} is too open", mode & 0o777),
            ));
        }
        let mut raw = Zeroizing::new([0u8; SECRET_KEY_LEN]);
        file.read_exact(raw.as_mut())
            .map_err(|e| store_err(&path, e))?;
        Ok(SecretKey::from_bytes(&raw))
    }

    /// Replaces `state.json` atomically (write, sync, rename).
    pub(crate) fn save(&self, saved: &Saved) -> Result<()> {
        let dir = self.make_dir(&saved.community_id)?;
        let (tmp, path) = (dir.join("state.json.tmp"), dir.join("state.json"));
        let text = serde_json::to_vec_pretty(saved).map_err(|e| store_err(&path, e))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| store_err(&tmp, e))?;
        file.write_all(&text)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&tmp, &path))
            .map_err(|e| store_err(&path, e))
    }

    /// Every saved community; a directory without a readable state is skipped.
    pub(crate) fn load_all(&self) -> Vec<Saved> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        entries
            .filter_map(std::result::Result::ok)
            .filter_map(|e| fs::read(e.path().join("state.json")).ok())
            .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
            .collect()
    }

    /// Forgets a community (after leaving it or being removed).
    pub(crate) fn remove(&self, community: &CommunityId) -> Result<()> {
        let dir = self.dir(community);
        fs::remove_dir_all(&dir).map_err(|e| store_err(&dir, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(community: CommunityId) -> Saved {
        Saved {
            community_id: community,
            host_id: HostId::from_bytes([7; 32]),
            friend: 3,
            member_id: MemberId::from_bytes([9; 16]),
            member_seq: 41,
            channel_seqs: vec![(ChannelId::from_bytes([1; 16]), 12)],
        }
    }

    #[test]
    fn keys_are_private_never_overwritten_and_load_back() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let community = CommunityId::from_bytes([5; 32]);
        let key = SecretKey::generate().unwrap();
        store.create_key(&community, "member.key", &key).unwrap();
        let path = tmp
            .path()
            .join("zaun")
            .join(community.to_b64())
            .join("member.key");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let other = SecretKey::generate().unwrap();
        assert!(store.create_key(&community, "member.key", &other).is_err());
        let loaded = store.load_key(&community, "member.key").unwrap();
        assert_eq!(loaded.public_key(), key.public_key());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            store.load_key(&community, "member.key").is_err(),
            "too open"
        );
    }

    #[test]
    fn state_round_trips_and_holds_no_key() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let community = CommunityId::from_bytes([5; 32]);
        store.save(&saved(community)).unwrap();
        assert_eq!(store.load_all(), vec![saved(community)]);
        let text = fs::read_to_string(
            tmp.path()
                .join("zaun")
                .join(community.to_b64())
                .join("state.json"),
        )
        .unwrap();
        assert!(!text.contains("key"), "{text}");
        store.remove(&community).unwrap();
        assert!(store.load_all().is_empty());
    }
}
