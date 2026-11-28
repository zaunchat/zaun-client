//! DeleteUpload, and an upload made again: its job stops, the messages waiting fail, the file leaves the servers and the record goes.

use std::sync::atomic::Ordering;

use crate::types::Event;
use crate::types::model::UploadState;

use super::shared::{Phase, SharedUpload};
use super::transfers::FileKey;
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;
use crate::xftp::description::FileDescription;

impl<A: AgentPort> Engine<A> {
    pub(crate) fn delete_upload(&mut self, name: &str) -> Result<()> {
        let rec = self
            .shared_upload(name)?
            .ok_or_else(|| fail(Code::RequestFailed, "no upload of that name"))?;
        self.drop_shared(name, rec, "the upload was deleted")?;
        let name = name.to_owned();
        self.emit(Event::Upload {
            name,
            state: UploadState::Deleted,
        });
        Ok(())
    }

    /// Forgets the upload `name`: `why` tells the messages still waiting for it.
    pub(super) fn drop_shared(&mut self, name: &str, rec: SharedUpload, why: &str) -> Result<()> {
        let key = FileKey::shared(rec.id);
        if let Some(active) = self.files.active.remove(&key) {
            active.cancel.store(true, Ordering::Relaxed);
            self.files.shared.remove(&rec.id);
        }
        self.forget_shared(name)?;
        self.fail_waiting(&rec.waiting, why);
        match rec.phase {
            Phase::Ready { sender, .. } => match FileDescription::parse(&sender) {
                Ok(fd) => self.files.transfers.delete_remote(fd),
                Err(e) => self
                    .log
                    .line(format_args!("an upload not deleted from its servers: {e}")),
            },
            Phase::Uploading | Phase::Failed(_) => {}
        }
        Ok(())
    }
}
