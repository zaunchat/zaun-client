//! A transfer job's result back on the engine thread (Subscriber.hs `processAgentMsgSndFile`, `processAgentMsgRcvFile`).

use std::path::PathBuf;

use crate::types::model::FileState;

use super::transfers::{FileDone, FileKey};
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;

impl<A: AgentPort> Engine<A> {
    pub(crate) fn on_file_done(&mut self, done: FileDone) {
        let outcome = match done {
            FileDone::Progress { key, job, percent } => self.on_progress(key, job, percent),
            FileDone::UploadProgress {
                key,
                job,
                sent,
                total,
            } => {
                self.on_upload_progress(key, job, sent, total);
                Ok(())
            }
            FileDone::Uploaded { key, job, result } => {
                let result = result.map(|s| (vec![s.description], s.expires));
                self.on_finished(key, job, result)
            }
            FileDone::UploadedForMembers { key, job, result } => {
                let result = result.map(|s| (s.descriptions, s.expires));
                self.on_finished(key, job, result)
            }
            FileDone::Downloaded { key, job, result } => self.on_downloaded(key, job, result),
            FileDone::SharedUploaded { key, job, result } => {
                self.on_shared_uploaded(key, job, result)
            }
            FileDone::RecipientsAdded { key, job, result } => {
                self.on_recipients_added(key, job, result)
            }
        };
        if let Err(e) = outcome {
            self.log
                .line(format_args!("a file transfer failed: {}", e.detail));
        }
    }

    /// Progress of a run still wanted; a cancelled or older run says nothing more.
    fn on_progress(&mut self, key: FileKey, job: u64, percent: u8) -> Result<()> {
        if !self.files.is_current(key, job) {
            return Ok(());
        }
        let (it, rec) = self.file_of(key.chat(), key.item)?;
        let now = match Self::file_state(&it, &rec) {
            Some(FileState::Sending { percent: p }) if p < percent => {
                FileState::Sending { percent }
            }
            Some(FileState::Receiving { percent: p }) if p < percent => {
                FileState::Receiving { percent }
            }
            Some(_) | None => return Ok(()),
        };
        self.show_file(key.chat(), key.item, &rec, now)
    }

    /// `result`: each recipient description (one, or one per member) and when they expire.
    fn on_finished(
        &mut self,
        key: FileKey,
        job: u64,
        result: Result<(Vec<String>, Option<i64>), String>,
    ) -> Result<()> {
        if !self.files.finish(key, job) {
            return Ok(());
        }
        self.settle(key, result)
    }

    /// A file message's descriptions, or why there are none: they go out, or it fails.
    pub(super) fn settle(
        &mut self,
        key: FileKey,
        result: Result<(Vec<String>, Option<i64>), String>,
    ) -> Result<()> {
        let tag = self.files.tags.remove(&key);
        let outcome = match result {
            Ok((descriptions, expires)) => {
                self.on_uploaded(key, descriptions, expires, tag.as_ref())
            }
            Err(e) => Err(fail(Code::RequestFailed, format!("upload failed: {e}"))),
        };
        if let Err(e) = &outcome {
            if let Some(t) = &tag {
                self.file_failed(key, t.tag, &e.detail);
            }
            self.end_failed(key)?;
        }
        outcome
    }

    fn on_downloaded(
        &mut self,
        key: FileKey,
        job: u64,
        result: Result<PathBuf, String>,
    ) -> Result<()> {
        self.files.streamed.remove(&key);
        if !self.files.finish(key, job) {
            // Cancelled, or an older run: the copy it made is not wanted.
            if let Ok(p) = result
                && let Err(e) = self.files.store.remove(&self.files.dir, &p)
            {
                self.log
                    .line(format_args!("an unwanted copy was not deleted: {e}"));
            }
            return Ok(());
        }
        let (chat, item) = (key.chat(), key.item);
        let (_, mut rec) = self.file_of(chat, item)?;
        rec.active = false;
        match result {
            Ok(path) => {
                rec.local = Some(path.clone());
                self.save_file(chat, item, &rec)?;
                self.show_file(chat, item, &rec, FileState::Received(path))
            }
            Err(e) => {
                self.save_file(chat, item, &rec)?;
                self.show_file(chat, item, &rec, FileState::Failed)?;
                Err(fail(Code::RequestFailed, format!("download failed: {e}")))
            }
        }
    }

    fn end_failed(&mut self, key: FileKey) -> Result<()> {
        let (chat, item) = (key.chat(), key.item);
        self.take_file_members(chat, item)?;
        let (_, mut rec) = self.file_of(chat, item)?;
        rec.active = false;
        self.save_file(chat, item, &rec)?;
        self.show_file(chat, item, &rec, FileState::Failed)
    }
}
