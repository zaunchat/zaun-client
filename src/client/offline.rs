//! A stopped client's uploads, listed and released straight from its store: no engine, no agent, no network.

use super::builder::ClientBuilder;
use super::error::Result;
use super::spawn::{STORE_FILE, lock};
use crate::engine::files::{forget_stored, stored_names};
use crate::store::{Store, StoreError};

impl ClientBuilder {
    /// The names of the uploads the folder's store holds (made with `UploadFile` or taken
    /// over with `AdoptUpload`), read without starting the client; none without a store.
    ///
    /// # Errors
    /// [`Error::Locked`](super::Error::Locked) while a client has the store open; the store's
    /// own errors (no key, a wrong key).
    pub fn stored_uploads(self) -> Result<Vec<String>> {
        self.with_store(|store| Ok(stored_names(store)?))
    }

    /// Forgets the uploads `names` in the folder's store without starting the client, as
    /// `Request::ReleaseUpload` does in a running one: nothing is deleted from the file
    /// servers, nothing is sent and no event is told, so their sender descriptions leave the
    /// store. For a client that is stopped (a host purging a community). Returns the names
    /// that were there; one that is not is skipped.
    ///
    /// # Errors
    /// As [`stored_uploads`](Self::stored_uploads).
    pub fn release_stored_uploads<S: AsRef<str>>(self, names: &[S]) -> Result<Vec<String>> {
        self.with_store(|store| {
            let mut released = Vec::new();
            for name in names {
                if forget_stored(store, name.as_ref())? {
                    released.push(name.as_ref().to_owned());
                }
            }
            Ok(released)
        })
    }

    /// Runs `f` on the folder's store under the folder's lock; `T::default()` without one.
    fn with_store<T: Default>(self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        if self.config.key.is_empty() {
            return Err(
                StoreError::Invalid("no store key: set one with ClientBuilder::key").into(),
            );
        }
        let path = self.config.dir.join(STORE_FILE);
        if !path.exists() {
            return Ok(T::default());
        }
        let _lock = lock(&self.config.dir)?;
        let mut store = Store::open(&path, &self.config.key)?;
        f(&mut store)
    }
}
