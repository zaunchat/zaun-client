//! What survives a restart, under `<dir>/zaun/<community>/`: the member key and, for an owner,
//! the community root key and recovery key (all mode 0600; the member key is never
//! overwritten), and `state.json`, which holds no secret: the host, the address dialled, the
//! SimpleX friend id, the binding, the stream cursors with the host incarnation they belong to,
//! and the pinned member key hashes. `pair.json` beside it keeps the verified signed descriptor and delegation
//! (public), so a reconnect's welcome can leave them out (specification §6.2), and the root
//! rotation chain they verified with, so a later descriptor that embeds only its own newest
//! rotation still verifies (§4.6).

use serde::{Deserialize, Serialize};
use zaun_community_protocol::ids::{ChannelId, CommunityId, HostId, Incarnation, MemberId};
use zaun_community_protocol::json::SignedJson;
use zaun_community_protocol::keys::PublicKey;
use zaun_community_protocol::signed::{AcceptedState, DelegationRef, SignedRootRotation};

use crate::pins::PinMap;

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use dir::Store;
#[cfg(target_arch = "wasm32")]
pub(crate) use kv::Store;

/// One community's saved state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Saved {
    pub(crate) community_id: CommunityId,
    pub(crate) host_id: HostId,
    /// The host address this connection was made to, byte for byte (specification §4.2
    /// field 5): every welcome on it must name it among the delegation's `host_addresses`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) address: Option<String>,
    pub(crate) friend: i64,
    pub(crate) member_id: MemberId,
    pub(crate) member_seq: u64,
    pub(crate) channel_seqs: Vec<(ChannelId, u64)>,
    /// The host and the incarnation of its database the cursors belong to (§6.3): a host
    /// restored from a backup shows another, and the cursors then start again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) incarnation: Option<(HostId, Incarnation)>,
    /// The newest descriptor and delegation this client accepted (anti-rollback, §4.3 rule 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) accepted: Option<SavedAccepted>,
    /// A move to a new host not finished yet; a restart carries on with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) moving: Option<SavedMove>,
    /// Each member's key hash as first seen (trust on first sight); see [`crate::pins`].
    #[serde(default, skip_serializing_if = "PinMap::is_empty")]
    pub(crate) pins: PinMap,
}

/// The verified signed descriptor and delegation of a community, as `pair.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedPair {
    pub(crate) descriptor: SignedJson,
    pub(crate) delegation: SignedJson,
    /// The root rotations from the genesis key that verified them (`ValidPair::chain`); empty
    /// for a community never rotated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) rotations: Vec<SignedRootRotation>,
}

/// [`AcceptedState`] as saved: hashes and counters, nothing secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedAccepted {
    revision: u64,
    descriptor_hash: [u8; 32],
    delegation: Option<(u64, [u8; 32])>,
    rotation_seq: u64,
    root_hash: [u8; 32],
    next_root_hash: [u8; 32],
    min_suite: u8,
}

impl From<&AcceptedState> for SavedAccepted {
    fn from(a: &AcceptedState) -> Self {
        Self {
            revision: a.revision,
            descriptor_hash: a.descriptor_hash,
            delegation: a.delegation.map(|d| (d.epoch, d.delegation_hash)),
            rotation_seq: a.rotation_seq,
            root_hash: a.root_key_hash,
            next_root_hash: a.next_root_hash,
            min_suite: a.min_suite,
        }
    }
}

impl SavedAccepted {
    pub(crate) fn state(&self) -> AcceptedState {
        AcceptedState {
            revision: self.revision,
            descriptor_hash: self.descriptor_hash,
            delegation: self
                .delegation
                .map(|(epoch, delegation_hash)| DelegationRef {
                    epoch,
                    delegation_hash,
                }),
            rotation_seq: self.rotation_seq,
            root_key_hash: self.root_hash,
            next_root_hash: self.next_root_hash,
            min_suite: self.min_suite,
        }
    }
}

/// Where a community is moving: the new host and its addresses, as the root key signed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedMove {
    /// The new host's public key (not a secret).
    #[serde(rename = "host")]
    pub(crate) host_public: PublicKey,
    pub(crate) addresses: Vec<String>,
    /// The delegation epoch that names it; `None` when the owner said so directly.
    pub(crate) epoch: Option<u64>,
}

/// Files under `<dir>/zaun/`.
#[cfg(not(target_arch = "wasm32"))]
mod dir {
    use std::fs::{self, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use zaun_community_protocol::crypto::{SECRET_KEY_LEN, SecretKey};
    use zaun_community_protocol::ids::CommunityId;
    use zeroize::Zeroizing;

    use super::{Saved, SavedPair};
    use crate::error::{Error, Result};

    /// The `zaun/` directory of a client.
    #[derive(Debug, Clone)]
    pub(crate) struct Store {
        root: PathBuf,
    }

    fn store_err(path: &Path, e: impl std::fmt::Display) -> Error {
        Error::Store(format!("{}: {e}", path.display()))
    }

    /// Writes `dir/name` atomically (write, sync, rename), mode 0600.
    fn replace(dir: &Path, name: &str, text: &[u8]) -> Result<()> {
        let (tmp, path) = (dir.join(format!("{name}.tmp")), dir.join(name));
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| store_err(&tmp, e))?;
        file.write_all(text)
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&tmp, &path))
            .map_err(|e| store_err(&path, e))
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

        /// Whether key file `name` is there, readable or not.
        pub(crate) fn has_key(&self, community: &CommunityId, name: &str) -> bool {
            self.dir(community).join(name).exists()
        }

        /// Writes private file `name` (mode 0600) atomically, replacing it (the recovery key
        /// and its notes, a rotated root key).
        pub(crate) fn put_private(
            &self,
            community: &CommunityId,
            name: &str,
            bytes: &[u8],
        ) -> Result<()> {
            replace(&self.make_dir(community)?, name, bytes)
        }

        /// Private file `name`; `None` when it is not there or does not read.
        pub(crate) fn get_private(&self, community: &CommunityId, name: &str) -> Option<Vec<u8>> {
            fs::read(self.dir(community).join(name)).ok()
        }

        /// Overwrites private file `name` with zeros and removes it; a missing one is fine.
        pub(crate) fn delete_private(&self, community: &CommunityId, name: &str) -> Result<()> {
            let path = self.dir(community).join(name);
            let Ok(meta) = fs::metadata(&path) else {
                return Ok(());
            };
            let zeros = vec![0u8; usize::try_from(meta.len()).unwrap_or(0)];
            fs::write(&path, &zeros)
                .and_then(|()| fs::remove_file(&path))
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
            let text = serde_json::to_vec_pretty(saved).map_err(|e| store_err(&dir, e))?;
            replace(&dir, "state.json", &text)
        }

        /// Replaces `pair.json` atomically.
        pub(crate) fn save_pair(&self, community: &CommunityId, pair: &SavedPair) -> Result<()> {
            let dir = self.make_dir(community)?;
            let text = serde_json::to_vec(pair).map_err(|e| store_err(&dir, e))?;
            replace(&dir, "pair.json", &text)
        }

        /// The saved pair; `None` when there is none or it does not read.
        pub(crate) fn load_pair(&self, community: &CommunityId) -> Option<SavedPair> {
            let bytes = fs::read(self.dir(community).join("pair.json")).ok()?;
            serde_json::from_slice(&bytes).ok()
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
}

/// Rows of the SimpleX store's sealed key-value table, namespace `zaun`, keyed
/// `<community>/<name>`: they go into its snapshot and changes, sealed under the store key.
#[cfg(target_arch = "wasm32")]
mod kv {
    use zaun_community_protocol::crypto::{SECRET_KEY_LEN, SecretKey};
    use zaun_community_protocol::ids::CommunityId;
    use zeroize::Zeroizing;

    use super::{Saved, SavedPair};
    use crate::error::{Error, Result};
    use crate::sx::Sx;

    const NS: &str = "zaun";
    const STATE: &str = "state.json";
    const PAIR: &str = "pair.json";

    #[derive(Debug, Clone)]
    pub(crate) struct Store {
        sx: Sx,
    }

    fn row(community: &CommunityId, name: &str) -> Vec<u8> {
        format!("{}/{name}", community.to_b64()).into_bytes()
    }

    fn store_err(e: impl std::fmt::Display) -> Error {
        Error::Store(format!("zaun rows: {e}"))
    }

    impl Store {
        pub(crate) const fn new(sx: Sx) -> Self {
            Self { sx }
        }

        /// Writes a new key (`member.key` or `root.key`); an existing one is never replaced.
        pub(crate) fn create_key(
            &self,
            community: &CommunityId,
            name: &str,
            key: &SecretKey,
        ) -> Result<()> {
            let k = row(community, name);
            if self.sx.0.kv_get(NS, &k).map_err(store_err)?.is_some() {
                return Err(store_err(format!("{name} exists")));
            }
            self.sx
                .0
                .kv_put(NS, &k, key.expose_secret())
                .map_err(store_err)
        }

        /// Whether key row `name` is there.
        pub(crate) fn has_key(&self, community: &CommunityId, name: &str) -> bool {
            matches!(self.sx.0.kv_get(NS, &row(community, name)), Ok(Some(_)))
        }

        /// Writes private row `name`, replacing it.
        pub(crate) fn put_private(
            &self,
            community: &CommunityId,
            name: &str,
            bytes: &[u8],
        ) -> Result<()> {
            self.sx
                .0
                .kv_put(NS, &row(community, name), bytes)
                .map_err(store_err)
        }

        /// Private row `name`; `None` when it is not there or does not read.
        pub(crate) fn get_private(&self, community: &CommunityId, name: &str) -> Option<Vec<u8>> {
            self.sx.0.kv_get(NS, &row(community, name)).ok().flatten()
        }

        /// Deletes private row `name`; a missing one is fine.
        pub(crate) fn delete_private(&self, community: &CommunityId, name: &str) -> Result<()> {
            self.sx
                .0
                .kv_delete(NS, &row(community, name))
                .map_err(store_err)
        }

        pub(crate) fn load_key(&self, community: &CommunityId, name: &str) -> Result<SecretKey> {
            let raw = self
                .sx
                .0
                .kv_get(NS, &row(community, name))
                .map_err(store_err)?
                .map(Zeroizing::new)
                .ok_or_else(|| store_err(format!("no {name}")))?;
            let raw: &[u8; SECRET_KEY_LEN] = raw
                .as_slice()
                .try_into()
                .map_err(|_| store_err(format!("{name} has the wrong length")))?;
            Ok(SecretKey::from_bytes(raw))
        }

        pub(crate) fn save(&self, saved: &Saved) -> Result<()> {
            let text = serde_json::to_vec(saved).map_err(store_err)?;
            self.sx
                .0
                .kv_put(NS, &row(&saved.community_id, STATE), &text)
                .map_err(store_err)
        }

        pub(crate) fn save_pair(&self, community: &CommunityId, pair: &SavedPair) -> Result<()> {
            let text = serde_json::to_vec(pair).map_err(store_err)?;
            self.sx
                .0
                .kv_put(NS, &row(community, PAIR), &text)
                .map_err(store_err)
        }

        /// The saved pair; `None` when there is none or it does not read.
        pub(crate) fn load_pair(&self, community: &CommunityId) -> Option<SavedPair> {
            let bytes = self.sx.0.kv_get(NS, &row(community, PAIR)).ok()??;
            serde_json::from_slice(&bytes).ok()
        }

        /// Every saved community; a row that does not read is skipped.
        pub(crate) fn load_all(&self) -> Vec<Saved> {
            let Ok(keys) = self.sx.0.kv_keys(NS, b"") else {
                return Vec::new();
            };
            let suffix = format!("/{STATE}");
            keys.iter()
                .filter(|k| k.ends_with(suffix.as_bytes()))
                .filter_map(|k| self.sx.0.kv_get(NS, k).ok().flatten())
                .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
                .collect()
        }

        /// Forgets a community: its state and its keys.
        pub(crate) fn remove(&self, community: &CommunityId) -> Result<()> {
            let prefix = format!("{}/", community.to_b64());
            let keys = self
                .sx
                .0
                .kv_keys(NS, prefix.as_bytes())
                .map_err(store_err)?;
            for k in keys {
                self.sx.0.kv_delete(NS, &k).map_err(store_err)?;
            }
            Ok(())
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use zaun_community_protocol::crypto::SecretKey;

    use super::*;
    use crate::pins::{Seen, seen};

    fn saved(community: CommunityId) -> Saved {
        Saved {
            community_id: community,
            host_id: HostId::from_bytes([7; 32]),
            address: Some("simplex:/contact#/?v=2".into()),
            friend: 3,
            member_id: MemberId::from_bytes([9; 16]),
            member_seq: 41,
            channel_seqs: vec![(ChannelId::from_bytes([1; 16]), 12)],
            incarnation: Some((
                HostId::from_bytes([7; 32]),
                Incarnation::from_bytes([4; 16]),
            )),
            accepted: None,
            moving: None,
            pins: PinMap::new(),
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

    #[test]
    fn the_accepted_state_and_a_move_round_trip_and_older_files_still_load() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let community = CommunityId::from_bytes([5; 32]);
        let accepted = AcceptedState {
            revision: 3,
            descriptor_hash: [1; 32],
            delegation: Some(DelegationRef {
                epoch: 2,
                delegation_hash: [2; 32],
            }),
            rotation_seq: 0,
            root_key_hash: [3; 32],
            next_root_hash: [4; 32],
            min_suite: 1,
        };
        let host = SecretKey::generate().unwrap().public_key();
        let mut s = saved(community);
        s.accepted = Some(SavedAccepted::from(&accepted));
        s.moving = Some(SavedMove {
            host_public: host.clone(),
            addresses: vec!["simplex:/contact#/?v=2".into()],
            epoch: Some(2),
        });
        store.save(&s).unwrap();
        let back = store.load_all().pop().unwrap();
        assert_eq!(back, s);
        assert_eq!(back.accepted.unwrap().state(), accepted);
        assert_eq!(back.moving.unwrap().host_public, host);

        // A state.json written before moves, addresses and incarnations existed has none.
        let dir = tmp.path().join("zaun").join(community.to_b64());
        let mut v: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("state.json")).unwrap()).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("accepted");
        o.remove("moving");
        o.remove("address");
        o.remove("incarnation");
        fs::write(dir.join("state.json"), serde_json::to_vec(&v).unwrap()).unwrap();
        let old = store.load_all().pop().unwrap();
        assert_eq!((old.accepted, old.moving), (None, None));
        assert_eq!((old.address, old.incarnation), (None, None));
    }

    #[test]
    fn the_rotation_chain_is_kept_with_the_pair_and_an_older_pair_still_loads() {
        use zaun_community_protocol::client::owner::{self, DescriptorContent, HostInfo};

        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let (root, recovery) = (
            SecretKey::generate().unwrap(),
            SecretKey::generate().unwrap(),
        );
        let owner_key = SecretKey::generate().unwrap().public_key();
        let host = HostInfo::new(
            SecretKey::generate().unwrap().public_key(),
            vec!["simplex:/contact#/?v=2".into()],
        );
        let g = owner::genesis(
            &root,
            &recovery.public_key(),
            &owner_key,
            DescriptorContent::new("Rotated"),
            &host,
            1,
        )
        .unwrap();
        let rotation = owner::rotate_root(g.descriptor.object(), &recovery, 2)
            .unwrap()
            .link;
        let community = g.community_id();
        let pair = SavedPair {
            descriptor: g.descriptor.to_json(),
            delegation: g.delegation.to_json(),
            rotations: vec![rotation],
        };
        store.save_pair(&community, &pair).unwrap();
        assert_eq!(
            Store::new(tmp.path()).load_pair(&community),
            Some(pair.clone())
        );

        // A pair.json written before the chain was kept has no `rotations`.
        let path = tmp
            .path()
            .join("zaun")
            .join(community.to_b64())
            .join("pair.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(v.as_object_mut().unwrap().remove("rotations").is_some());
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let old = store.load_pair(&community).unwrap();
        assert!(old.rotations.is_empty());
        assert_eq!(old.descriptor, pair.descriptor);
    }

    #[test]
    fn pins_survive_a_reload_and_a_file_from_before_pins_still_loads() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let community = CommunityId::from_bytes([5; 32]);
        let mut s = saved(community);
        s.pins.insert(MemberId::from_bytes([1; 16]), [0xab; 32]);
        s.pins.insert(MemberId::from_bytes([2; 16]), [0xcd; 32]);
        store.save(&s).unwrap();
        assert_eq!(store.load_all(), vec![s.clone()]);
        // A fresh store on the same directory, as after a restart.
        let back = Store::new(tmp.path()).load_all().pop().unwrap();
        assert_eq!(back.pins, s.pins);
        let m = MemberId::from_bytes([1; 16]);
        assert_eq!(seen(&back.pins, &m, &[0xab; 32]), Seen::Same);
        assert_eq!(seen(&back.pins, &m, &[0xcd; 32]), Seen::Changed);

        // A state.json written before pins existed has no `pins` field.
        let path = tmp
            .path()
            .join("zaun")
            .join(community.to_b64())
            .join("state.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(v.as_object_mut().unwrap().remove("pins").is_some());
        fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let old = store.load_all().pop().unwrap();
        assert!(old.pins.is_empty());
        assert_eq!(old.member_seq, s.member_seq);
    }
}
