//! More recipients for a file put up once (`FADD`), when its spare descriptions ran out; the bytes do not go up again.

use super::shared::{Phase, SharedUpload};
use super::transfers::{AddFailed, AddReq, FileKey};
use crate::engine::agent_port::AgentPort;
use crate::engine::error::Result;
use crate::engine::machine::Engine;
use crate::xftp::description::FileDescription;

impl<A: AgentPort> Engine<A> {
    /// Asks the servers for `count` more recipients; the messages waiting keep waiting.
    pub(super) fn add_shared_recipients(
        &mut self,
        name: &str,
        mut rec: SharedUpload,
        sender: &str,
        count: usize,
    ) -> Result<()> {
        let sender = match FileDescription::parse(sender) {
            Ok(fd) => fd,
            Err(e) => {
                let detail = format!("the upload's description is unreadable: {e}");
                return self.shared_failed(name, rec, &detail);
            }
        };
        if let Err(e) = self.room_for_transfer() {
            return self.added_none(name, rec, &e.detail);
        }
        let id = self.files.shared_job(name);
        rec.id = id;
        self.save_shared(name, &rec)?;
        let key = FileKey::shared(id);
        let (job, cancel) = self.files.start(key);
        let req = AddReq {
            key,
            job,
            sender,
            count,
            cancel,
        };
        self.files
            .transfers
            .add_recipients(req, self.jobs.tx.clone());
        Ok(())
    }

    /// New recipient descriptions: they serve the messages waiting. A file the servers
    /// dropped fails the upload; another failure fails only the messages waiting now.
    pub(super) fn on_recipients_added(
        &mut self,
        key: FileKey,
        job: u64,
        result: std::result::Result<Vec<String>, AddFailed>,
    ) -> Result<()> {
        let Some(name) = self.finish_shared(key, job) else {
            return Ok(());
        };
        let Some(mut rec) = self.shared_upload(&name)?.filter(|r| r.id == key.item) else {
            return Ok(());
        };
        match result {
            Ok(more) => {
                if let Phase::Ready { spare, adding, .. } = &mut rec.phase {
                    spare.extend(more);
                    *adding = false;
                }
                self.serve_waiting(&name, rec)
            }
            Err(f) if f.gone => {
                let detail = format!("the servers no longer have the file: {}", f.detail);
                self.shared_failed(&name, rec, &detail)
            }
            Err(f) => {
                let detail = format!("recipients not added: {}", f.detail);
                self.added_none(&name, rec, &detail)
            }
        }
    }

    /// No recipients came: the messages waiting fail, and the upload stays for later sends.
    fn added_none(&mut self, name: &str, mut rec: SharedUpload, detail: &str) -> Result<()> {
        if let Phase::Ready { adding, .. } = &mut rec.phase {
            *adding = false;
        }
        let waiting = std::mem::take(&mut rec.waiting);
        self.save_shared(name, &rec)?;
        self.fail_waiting(&waiting, detail);
        Ok(())
    }
}
