//! A turn's writes in one SQLite transaction: each `atomic` inside it is a savepoint, and the turn commits once.

use super::db::Db;
use crate::store::StoreError;

impl Db {
    pub(super) fn tx_begin(&self) -> Result<(), StoreError> {
        self.exec(if self.grouped {
            "SAVEPOINT op"
        } else {
            "BEGIN IMMEDIATE"
        })
    }

    pub(super) fn tx_commit(&self) -> Result<(), StoreError> {
        self.exec(if self.grouped { "RELEASE op" } else { "COMMIT" })
    }

    /// Undoes the open `atomic` only; the turn's earlier writes stay.
    pub(super) fn tx_rollback(&self) {
        // The failing op's error is the one to report.
        if self.grouped {
            let _ = self.exec("ROLLBACK TO op");
            let _ = self.exec("RELEASE op");
        } else {
            let _ = self.exec("ROLLBACK");
        }
    }

    /// Opens the group (`on`) or commits it. A commit that fails rolls the whole group back.
    pub(super) fn set_group(&mut self, on: bool) -> Result<(), StoreError> {
        match (on, self.grouped) {
            (true, false) => {
                self.exec("BEGIN IMMEDIATE")?;
                self.grouped = true;
            }
            (false, true) => {
                self.grouped = false;
                if let Err(e) = self.exec("COMMIT") {
                    let _ = self.exec("ROLLBACK");
                    return Err(e);
                }
            }
            (true, true) | (false, false) => {}
        }
        Ok(())
    }
}
