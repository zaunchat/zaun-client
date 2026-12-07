//! A test seam: a SQLite store whose commits fail while a switch is on, as a full disk or a failed sync would fail them.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::db::Db;
use crate::store::open::Tagged;
use crate::store::{Store, StoreError};

impl Store {
    /// Opens the SQLite store at `path`; while `fail` is on, SQLite's commit hook turns every
    /// COMMIT into a rollback, and the COMMIT returns an error.
    pub(crate) fn open_with_commit_switch(
        path: &Path,
        key: &str,
        fail: Arc<AtomicBool>,
    ) -> Result<Store, StoreError> {
        let mut db = Db::open(path)?;
        db.conn
            .commit_hook(Some(move || fail.load(Ordering::SeqCst)))?;
        Store::with_rows(Box::new(db), key, Tagged::NotASnapshot)
    }
}
