//! A file put up once for many friends (`Request::UploadFile`): its record in the store, and how long its upload stays usable.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::engine::agent_port::AgentPort;
use crate::engine::error::Result;
use crate::engine::machine::Engine;
use crate::engine::records::{NS, decode};
#[cfg(feature = "native")]
use crate::store::Store;
use crate::store::StoreError;

/// Every record of a file put up once, for the start's sweep.
pub(super) const PREFIX: &[u8] = b"upload/";

/// A friend needs time to fetch the file after its description goes: an upload expiring
/// sooner than this is made again.
const MARGIN_MS: i64 = 2 * 3_600_000;

/// How long the servers keep a file when they do not say (the XFTP server's default).
const ASSUMED_LIFE_MS: i64 = 48 * 3_600_000;

/// A record's key. Eviction: when the upload is made again or deleted (`Request::DeleteUpload`).
fn key(name: &str) -> Vec<u8> {
    [PREFIX, name.as_bytes()].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct SharedUpload {
    /// The number of its job now running (`FileKey::shared`); only meaningful while it runs.
    pub(super) id: i64,
    pub(super) source: PathBuf,
    pub(super) file_name: String,
    pub(super) size: u64,
    pub(super) phase: Phase,
    /// File messages waiting for a description, as (friend, item), oldest first. Eviction:
    /// each leaves when its description goes or it fails; a restart fails them all.
    pub(super) waiting: Vec<(i64, i64)>,
    /// When the upload started, ms since the epoch.
    pub(super) made_ms: i64,
    /// Another client made it (`Request::AdoptUpload`): there is no local copy, and it is
    /// never made again here.
    #[serde(default)]
    pub(super) adopted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Phase {
    Uploading,
    Ready {
        /// The sender's description: it adds recipients and deletes the file.
        sender: String,
        /// Recipient descriptions not given to anyone yet. Eviction: one leaves per friend
        /// sent the file; at most `MAX_ADDED` come at a time.
        spare: Vec<String>,
        expires: Option<i64>,
        /// Recipients are being added (`FADD`).
        adding: bool,
    },
    Failed(String),
}

impl SharedUpload {
    /// Ready, and not expiring within the margin at `now_ms`.
    pub(super) fn usable(&self, now_ms: i64) -> bool {
        let Phase::Ready { expires, .. } = &self.phase else {
            return false;
        };
        let ends = expires.map_or(self.made_ms.saturating_add(ASSUMED_LIFE_MS), |s| {
            s.saturating_mul(1000)
        });
        ends.saturating_sub(MARGIN_MS) > now_ms
    }
}

/// The names of the uploads `store` holds (made here or adopted), for a client that is not
/// running.
#[cfg(feature = "native")]
pub(crate) fn stored_names(store: &mut Store) -> std::result::Result<Vec<String>, StoreError> {
    Ok(store
        .keys_with_prefix(NS, PREFIX)?
        .into_iter()
        .filter_map(|k| String::from_utf8(k[PREFIX.len()..].to_vec()).ok())
        .collect())
}

/// Forgets upload `name` in `store` of a client that is not running, as `ReleaseUpload` does
/// (nothing is deleted from the servers); whether it was there.
#[cfg(feature = "native")]
pub(crate) fn forget_stored(
    store: &mut Store,
    name: &str,
) -> std::result::Result<bool, StoreError> {
    let k = key(name);
    if store.get(NS, &k)?.is_none() {
        return Ok(false);
    }
    store.delete(NS, &k)?;
    Ok(true)
}

impl<A: AgentPort> Engine<A> {
    pub(super) fn shared_upload(&mut self, name: &str) -> Result<Option<SharedUpload>> {
        let Some(bytes) = self.store.get(NS, &key(name))? else {
            return Ok(None);
        };
        Ok(Some(decode(&bytes)?))
    }

    pub(super) fn save_shared(&mut self, name: &str, rec: &SharedUpload) -> Result<()> {
        self.put(&key(name), rec)?;
        Ok(())
    }

    pub(super) fn forget_shared(&mut self, name: &str) -> Result<()> {
        self.store.delete(NS, &key(name))?;
        Ok(())
    }

    /// After a restart nothing runs: an upload cut short failed, recipients being added are
    /// not, and the messages that waited have failed with their own records.
    pub(super) fn sweep_shared(&mut self) -> std::result::Result<(), StoreError> {
        for k in self.store.keys_with_prefix(NS, PREFIX)? {
            let Some(bytes) = self.store.get(NS, &k)? else {
                continue;
            };
            let mut rec: SharedUpload = decode(&bytes)?;
            match &mut rec.phase {
                Phase::Uploading => rec.phase = Phase::Failed("cut short by a restart".into()),
                Phase::Ready { adding, .. } => *adding = false,
                Phase::Failed(_) => {}
            }
            rec.waiting.clear();
            self.put(&k, &rec)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(expires: Option<i64>) -> SharedUpload {
        SharedUpload {
            id: 1,
            source: PathBuf::from("/data/f"),
            file_name: "f".into(),
            size: 5,
            phase: Phase::Ready {
                sender: String::new(),
                spare: Vec::new(),
                expires,
                adding: false,
            },
            waiting: Vec::new(),
            made_ms: 1_000_000,
            adopted: false,
        }
    }

    #[test]
    fn an_upload_expiring_within_two_hours_is_no_longer_usable() {
        let rec = ready(Some(100_000));
        let ends = 100_000_000;
        assert!(rec.usable(ends - MARGIN_MS - 1));
        assert!(!rec.usable(ends - MARGIN_MS));
        let unsaid = ready(None);
        assert!(unsaid.usable(1_000_000 + ASSUMED_LIFE_MS - MARGIN_MS - 1));
        assert!(!unsaid.usable(1_000_000 + ASSUMED_LIFE_MS - MARGIN_MS));
        let mut failed = ready(None);
        failed.phase = Phase::Failed("no".into());
        assert!(!failed.usable(0));
    }
}
