//! UploadFile: a file goes up once, its spare recipient descriptions kept for `SendUploaded`; an upload still usable is not made again.

use std::path::Path;

use crate::types::Event;
use crate::types::model::{ChunkPlan, UploadState};

use super::send::file_name;
use super::shared::{Phase, SharedUpload};
use super::transfers::{FileKey, SharedSent, UploadReq};
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;

impl<A: AgentPort> Engine<A> {
    pub(crate) fn upload_file(&mut self, name: &str, path: &Path, plan: ChunkPlan) -> Result<()> {
        if self.files.servers.is_empty() {
            return Err(fail(Code::RequestFailed, "no file server"));
        }
        let (source, size) = self.files.store.source(&self.files.dir, path)?;
        let now = self.clock.wall_ms();
        if let Some(rec) = self.shared_upload(name)? {
            if rec.adopted {
                return Err(fail(
                    Code::RequestFailed,
                    "an adopted upload is not made here",
                ));
            }
            let same = rec.source == source && rec.size == size;
            match &rec.phase {
                Phase::Uploading if same && self.files.runs(rec.id) => return Ok(()),
                Phase::Ready { expires, .. } if same && rec.usable(now) => {
                    let state = UploadState::Ready { expires: *expires };
                    let name = name.to_owned();
                    self.emit(Event::Upload { name, state });
                    return Ok(());
                }
                Phase::Uploading | Phase::Ready { .. } | Phase::Failed(_) => {}
            }
            self.drop_shared(name, rec, "the upload was made again")?;
        }
        self.room_for_transfer()?;
        let file_name = file_name(&source)?;
        let id = self.files.shared_job(name);
        let rec = SharedUpload {
            id,
            source: source.clone(),
            file_name: file_name.clone(),
            size,
            phase: Phase::Uploading,
            waiting: Vec::new(),
            made_ms: now,
            adopted: false,
        };
        self.save_shared(name, &rec)?;
        let key = FileKey::shared(id);
        let (job, cancel) = self.files.start(key);
        let req = UploadReq {
            key,
            members: None,
            job,
            source,
            name: file_name,
            work_dir: self.files.dir.join("xftp-tmp"),
            servers: self.files.servers.clone(),
            plan,
            cancel,
        };
        self.files.transfers.upload(req, self.jobs.tx.clone());
        Ok(())
    }

    /// The upload's result: ready with its spare descriptions, which serve the messages
    /// waiting, or failed with them.
    pub(super) fn on_shared_uploaded(
        &mut self,
        key: FileKey,
        job: u64,
        result: Result<SharedSent, String>,
    ) -> Result<()> {
        let Some(name) = self.finish_shared(key, job) else {
            return Ok(());
        };
        let Some(mut rec) = self.shared_upload(&name)?.filter(|r| r.id == key.item) else {
            return Ok(());
        };
        match result {
            Ok(up) => {
                rec.phase = Phase::Ready {
                    sender: up.sender,
                    spare: up.descriptions,
                    expires: up.expires,
                    adding: false,
                };
                let state = UploadState::Ready {
                    expires: up.expires,
                };
                self.emit(Event::Upload {
                    name: name.clone(),
                    state,
                });
                self.serve_waiting(&name, rec)
            }
            Err(e) => self.shared_failed(&name, rec, &format!("upload failed: {e}")),
        }
    }

    /// How far a run still wanted got, told against its upload's name.
    pub(super) fn on_upload_progress(&mut self, key: FileKey, job: u64, sent: u64, total: u64) {
        if !self.files.is_current(key, job) {
            return;
        }
        if let Some(name) = self.files.shared.get(&key.item) {
            let name = name.clone();
            self.emit(Event::UploadProgress { name, sent, total });
        }
    }

    /// The name of the upload a shared job ran for, once, when it is the run still wanted.
    pub(super) fn finish_shared(&mut self, key: FileKey, job: u64) -> Option<String> {
        if !self.files.finish(key, job) {
            return None;
        }
        self.files.shared.remove(&key.item)
    }

    /// The upload is no good: the messages waiting fail, and the caller hears why.
    pub(super) fn shared_failed(
        &mut self,
        name: &str,
        mut rec: SharedUpload,
        detail: &str,
    ) -> Result<()> {
        rec.phase = Phase::Failed(detail.to_owned());
        let waiting = std::mem::take(&mut rec.waiting);
        self.save_shared(name, &rec)?;
        self.fail_waiting(&waiting, detail);
        let state = UploadState::Failed {
            detail: detail.to_owned(),
        };
        let name = name.to_owned();
        self.emit(Event::Upload { name, state });
        Ok(())
    }
}
