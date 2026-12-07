//! `Store`: a backend of sealed rows and the sealer, with its one way to write: `atomic`.

#[cfg(feature = "native")]
use std::path::Path;

use super::StoreError;
use super::memory::{Memory, Tables};
use super::open::Tagged;
use super::rows::Rows;
use super::seal::Sealer;
use super::snapshot::Link;

pub struct Store {
    pub(super) rows: Box<dyn Rows>,
    pub(super) sealer: Sealer,
    /// Counts committed writes, so an owner can tell the store changed.
    pub(super) rev: u64,
    /// The last save a delta would follow; none until a tagged snapshot was saved or opened.
    pub(super) chain: Option<Link>,
}

impl Store {
    /// Opens or creates the SQLite store at `path`. A key that does not open the check row is
    /// `WrongKey`. Dropping the store closes it.
    #[cfg(feature = "native")]
    pub fn open(path: &Path, key: &str) -> Result<Store, StoreError> {
        Self::with_rows(
            Box::new(super::sql::Db::open(path)?),
            key,
            Tagged::NotASnapshot,
        )
    }

    /// A new, empty store held in memory; `export_snapshot` is how it outlives the process.
    pub fn open_memory(key: &str) -> Result<Store, StoreError> {
        Self::with_rows(
            Box::new(Memory::new(Tables::default())),
            key,
            Tagged::NotASnapshot,
        )
    }

    /// Until [`end_group`](Self::end_group), the writes go in one transaction, each write still
    /// all or nothing within it: on SQLite a commit per write costs more than the write. A
    /// group not ended is rolled back when the store closes.
    pub fn begin_group(&mut self) -> Result<(), StoreError> {
        self.rows.group(true)
    }

    /// Commits the group. On an error nothing the group wrote is kept.
    pub fn end_group(&mut self) -> Result<(), StoreError> {
        self.rows.group(false)
    }

    /// The SQLite store's write-ahead log: synced, it makes every commit so far durable
    /// (`synchronous = NORMAL` does not sync at each commit). None for a store in memory.
    #[must_use]
    pub fn log_file(&self) -> Option<std::path::PathBuf> {
        self.rows.log_file()
    }

    /// How many writes have been committed since the store was opened.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.rev
    }

    /// `f` in one transaction; any error rolls everything back.
    pub(super) fn atomic<R>(
        &mut self,
        f: impl FnOnce(&mut dyn Rows, &Sealer) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        self.rows.begin()?;
        let done = f(&mut *self.rows, &self.sealer).and_then(|r| {
            self.rows.commit()?;
            Ok(r)
        });
        match done {
            Ok(r) => {
                self.rev += 1;
                Ok(r)
            }
            Err(e) => {
                self.rows.rollback();
                Err(e)
            }
        }
    }
}
