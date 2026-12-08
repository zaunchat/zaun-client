//! Files over XFTP, for friends and groups: sending, fetching, cancelling, opening and locating a message's file, and the friend's or member's file offers (Commands.hs `APISendMessages`, `CancelFile`; Subscriber.hs `processFileInvitation`, `processFDMessage`, `xFileCancel`).

mod body;
mod cancel;
mod config;
mod descr;
mod done;
mod forget;
mod history;
mod inbound;
mod locate;
#[cfg(any(feature = "wasm", test))]
mod mem_files;
mod offer;
mod outcome;
#[cfg(any(feature = "wasm", test))]
mod queued;
#[cfg(feature = "native")]
mod real;
mod receive;
#[cfg(any(feature = "wasm", test))]
mod runner;
mod send;
mod shared;
mod shared_add;
mod shared_adopt;
mod shared_drop;
mod shared_send;
mod shared_upload;
mod state;
mod store;
#[cfg(any(feature = "wasm", test))]
mod stream;
mod tagged;
mod throttle;
pub(crate) mod transfers;
mod uploaded;

#[cfg(feature = "native")]
pub(crate) use shared::{forget_stored, stored_names};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub(crate) use body::edit_caption;
pub(crate) use history::HistoryFile;
pub(crate) use inbound::offer;
#[cfg(feature = "wasm")]
pub use mem_files::DEFAULT_LIMIT;
#[cfg(any(feature = "wasm", test))]
pub use mem_files::MemFiles;
#[cfg(feature = "wasm")]
pub use queued::queue;
#[cfg(feature = "wasm")]
pub use runner::FileRunner;
pub use send::FileMeta;
pub(crate) use shared_adopt::Adopt;
pub use store::{DiskFiles, FileStore};
#[cfg(feature = "wasm")]
pub use stream::FileStream;
pub use transfers::{FileDone, FileKey, Transfers};
pub(crate) use uploaded::descr_parts;

use crate::engine::agent_port::ConnId;
use crate::xftp::XftpServer;

/// Transfers started at once; more are refused, so the queue behind the two threads is bounded.
pub const MAX_ACTIVE: usize = 16;

/// A transfer in flight: its run number and the flag that stops it.
#[derive(Debug)]
pub struct Active {
    pub job: u64,
    pub cancel: Arc<AtomicBool>,
}

/// What the engine keeps about files: where they live, the servers, and the transfers in flight.
pub struct Files {
    /// The engine's data folder (the config's `dir`).
    pub dir: PathBuf,
    /// The servers an upload goes to, and the ones a download is approved from.
    pub servers: Vec<XftpServer>,
    pub transfers: Box<dyn Transfers>,
    /// Where local copies live: the data folder, or memory.
    pub store: Box<dyn FileStore>,
    /// Eviction: an entry leaves when its job's result arrives or the transfer is cancelled.
    pub active: HashMap<FileKey, Active>,
    /// The tag of a tagged file send while it uploads. Eviction: an entry leaves when the
    /// upload's result arrives or the file is cancelled; none survives a restart.
    pub(crate) tags: HashMap<FileKey, FileTag>,
    /// The file put up once that each running shared job (`FileKey::shared`) is for, by
    /// number. Eviction: an entry leaves when its job's result arrives or the upload is
    /// dropped; none survives a restart.
    pub(crate) shared: HashMap<i64, String>,
    /// Received files to read while they download (`Request::StreamFile`) rather than fetch
    /// whole. Eviction: an entry leaves when its download's result arrives or it is
    /// cancelled; none survives a restart.
    pub(crate) streamed: HashSet<FileKey>,
    next_job: u64,
    next_shared: i64,
}

/// A tagged file send waiting for its upload, and the recipients its offer already failed.
#[derive(Debug)]
pub(crate) struct FileTag {
    pub(crate) tag: u64,
    /// Eviction: with the entry; bounded by the file's recipients.
    pub(crate) failed: HashSet<ConnId>,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            dir: PathBuf::new(),
            servers: Vec::new(),
            transfers: Box::new(transfers::NoTransfers),
            store: Box::new(DiskFiles),
            active: HashMap::new(),
            tags: HashMap::new(),
            shared: HashMap::new(),
            streamed: HashSet::new(),
            next_job: 0,
            next_shared: 0,
        }
    }
}

impl Files {
    /// Records a new run of `key`'s transfer; the run number and its cancel flag.
    pub fn start(&mut self, key: FileKey) -> (u64, Arc<AtomicBool>) {
        self.next_job += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = self.next_job;
        let active = Active {
            job,
            cancel: Arc::clone(&cancel),
        };
        self.active.insert(key, active);
        (job, cancel)
    }

    /// Takes the transfer out when `job` is still the run wanted; a result of an older run is not.
    pub fn finish(&mut self, key: FileKey, job: u64) -> bool {
        if self.active.get(&key).is_some_and(|a| a.job == job) {
            self.active.remove(&key);
            return true;
        }
        false
    }

    /// A new number for a job of the file put up once as `name`.
    pub(crate) fn shared_job(&mut self, name: &str) -> i64 {
        self.next_shared += 1;
        self.shared.insert(self.next_shared, name.to_owned());
        self.next_shared
    }

    /// Whether a job of a file put up once runs under `id`.
    #[must_use]
    pub(crate) fn runs(&self, id: i64) -> bool {
        self.active.contains_key(&FileKey::shared(id))
    }

    #[must_use]
    pub fn is_current(&self, key: FileKey, job: u64) -> bool {
        self.active.get(&key).is_some_and(|a| a.job == job)
    }

    /// Whether `server` is one the user's list holds, passwords aside (`getUnknownSrvs`).
    #[must_use]
    pub fn knows(&self, server: &XftpServer) -> bool {
        let bare = server.without_auth();
        self.servers.iter().any(|k| k.without_auth() == bare)
    }
}

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Files")
            .field("active", &self.active.len())
            .finish_non_exhaustive()
    }
}
