//! A file read while it downloads: one stream shared by the transfer runner, which fetches its chunks, and the application, which reads it at any offset.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::xftp::{Checked, Failure, MemStream, XftpError};

/// Chunks a stream holds at most: about four of the largest chunks.
pub const STREAM_CACHE: u64 = 16 << 20;
/// How far past the last read a stream fetches before it is asked: two of the largest chunks.
pub const STREAM_AHEAD: u64 = 8 << 20;

struct Inner {
    machine: MemStream,
    cancel: Arc<AtomicBool>,
    /// A reader took a handle (`take`); until then nobody has had a chance to.
    taken: bool,
}

/// Cloned handles read the same stream. Closing it (or the client) stops its transfer.
#[derive(Clone)]
pub struct FileStream(Arc<Mutex<Inner>>);

impl FileStream {
    pub(crate) fn new(machine: MemStream, cancel: Arc<AtomicBool>) -> Self {
        Self(Arc::new(Mutex::new(Inner {
            machine,
            cancel,
            taken: false,
        })))
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut MemStream) -> R) -> R {
        f(&mut self.inner().machine)
    }

    /// Up to `len` content bytes from `offset`, each from a chunk that matched its digest; fewer
    /// when the range runs past what is held, none at the end. `None` while the first chunk is
    /// on its way: ask again later.
    ///
    /// # Errors
    /// The stream failed or was closed.
    pub fn read(&self, offset: u64, len: u64) -> Result<Option<Vec<u8>>, Failure> {
        self.inner().machine.read(offset, len)
    }

    /// Nobody waits for the read at `offset` any more.
    pub fn release(&self, offset: u64) {
        self.inner().machine.release(offset);
    }

    /// The content's length, once the first chunk told it.
    #[must_use]
    pub fn size(&self) -> Option<u64> {
        self.inner().machine.size()
    }

    /// Encrypted bytes fetched, and the file's total.
    #[must_use]
    pub fn progress(&self) -> (u64, u64) {
        self.inner().machine.progress()
    }

    /// The whole-file checks, once every chunk went through them.
    #[must_use]
    pub fn verdict(&self) -> Option<Result<Checked, Failure>> {
        self.inner().machine.verdict().cloned()
    }

    /// Why the stream stopped, if it did.
    #[must_use]
    pub fn failure(&self) -> Option<Failure> {
        self.inner().machine.failure().cloned()
    }

    /// The content must be `size` bytes with SHA3-256 `sha3_256`: the stream checks it itself
    /// (the length from the first chunk, the hash with the whole-file verdict) and fails as a
    /// failed check when it is not, whether or not anyone waits for the verdict.
    pub fn expect(&self, size: u64, sha3_256: [u8; 32]) {
        self.inner().machine.expect(size, sha3_256);
    }

    /// Stops the stream because its content is not what the application was promised
    /// (`what`): reads after fail as a failed check would.
    pub fn refuse(&self, what: &'static str) {
        let mut g = self.inner();
        g.cancel.store(true, Ordering::Relaxed);
        g.machine.fail(&XftpError::Mismatch(what));
    }

    /// A handle for a reader. From now on the stream ends once its checks are done and no
    /// handle is left; before, it waits for its reader however late that comes.
    pub(crate) fn take(&self) -> Self {
        self.inner().taken = true;
        self.clone()
    }

    /// Whether a reader took it and every handle is gone: only the runner holds it.
    pub(crate) fn let_go(&self) -> bool {
        let g = self.inner();
        g.taken && Arc::strong_count(&self.0) == 1
    }

    /// Stops the transfer; reads after fail.
    pub fn close(&self) {
        let mut g = self.inner();
        g.cancel.store(true, Ordering::Relaxed);
        g.machine.fail(&XftpError::Cancelled);
    }
}

impl std::fmt::Debug for FileStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileStream").finish_non_exhaustive()
    }
}
