//! WAL checkpoints on a thread of their own, with its own connection: a checkpoint copies the log into the database file and syncs both, which held up the engine's writes while it ran.

use std::path::Path;
use std::thread::JoinHandle;

use crossbeam_channel::{TrySendError, bounded};
use rusqlite::Connection;
use rusqlite::hooks::Wal;

use super::db::BUSY_TIMEOUT;
use crate::store::StoreError;

/// SQLite's own autocheckpoint threshold: a checkpoint is asked for once the log holds this
/// many pages.
const CHECKPOINT_PAGES: i32 = 1000;
/// Past this many pages the writer checkpoints itself, as SQLite does by default: the
/// thread is not keeping up, and the log must not grow without end.
const WRITER_CHECKPOINT_PAGES: i32 = 16 * CHECKPOINT_PAGES;

/// The checkpoint thread. It ends once the writer's connection is closed, which drops the
/// only sender; so the `Db` closes that connection first, then joins it here.
pub(super) struct Checkpointer(Option<JoinHandle<()>>);

impl Checkpointer {
    /// Starts the thread for the database at `path`, and makes `conn`'s commits ask it for a
    /// checkpoint in place of SQLite's own.
    pub(super) fn start(path: &Path, conn: &mut Connection) -> Result<Self, StoreError> {
        let own = Connection::open(path)?;
        own.busy_timeout(BUSY_TIMEOUT)?;
        // One request waiting is enough: a checkpoint takes every page logged before it.
        let (ask, asked) = bounded::<()>(1);
        let thread = std::thread::Builder::new()
            // Linux keeps 15 bytes of a thread name.
            .name("store-ckpt".into())
            .spawn(move || {
                for () in asked {
                    // PASSIVE never waits for the writer; what it leaves goes next time.
                    let _ = own.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
                }
            })?;
        conn.wal_hook(Some(move |wal: &mut Wal, pages| {
            let gone = pages >= CHECKPOINT_PAGES
                && matches!(ask.try_send(()), Err(TrySendError::Disconnected(())));
            if gone || pages >= WRITER_CHECKPOINT_PAGES {
                // An error here would fail the commit, which has happened all the same.
                let _ = wal.checkpoint();
            }
            Ok(())
        }))?;
        Ok(Self(Some(thread)))
    }
}

impl Drop for Checkpointer {
    fn drop(&mut self) {
        if let Some(t) = self.0.take() {
            let _ = t.join();
        }
    }
}
