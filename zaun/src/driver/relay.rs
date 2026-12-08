//! Relay-only uploads (specification §8.5): the file goes up to the XFTP servers once, its upload is released here, and its sender description goes to the caller for `attachment.upload`.

use std::path::PathBuf;

use crossbeam_channel::Sender;
use simplex_client::Request as SxRequest;
use simplex_client::types::model::{ChunkPlan, SenderDescription, UploadState};
use zaun_community_protocol::command::attachment::SenderFile;
use zaun_community_protocol::limits::ATTACHMENT_SIZE_MAX;

use super::run::Driver;
use super::state::UploadProgress;
use crate::error::{Error, Result};
use crate::upload::expires_ms;
use crate::wire::RELAY_PREFIX;

/// What the name of an upload taken back only to be deleted starts with.
const RECLAIM_PREFIX: &str = "zaun-reclaim/";

/// A fresh upload name under `prefix` (well within SimpleX's 128 bytes).
fn fresh(prefix: &str) -> Result<String> {
    let id = zaun_community_protocol::ids::AttachmentId::random()
        .map_err(|_| Error::Protocol("no randomness".into()))?;
    Ok(format!("{prefix}{}", id.to_b64()))
}

/// The name of a new relay upload.
///
/// # Errors
/// No randomness.
pub(crate) fn relay_name() -> Result<String> {
    fresh(RELAY_PREFIX)
}

/// Where a relay upload is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// `UploadFile` sent; waiting for `Ready`.
    Uploading,
    /// `ReleaseUpload` sent; waiting for `Released`.
    Releasing,
}

/// A relay upload on its way, by upload name.
pub(crate) struct RelayWait {
    pub(crate) staged: PathBuf,
    pub(crate) phase: Phase,
    /// Wall ms after which it is given up.
    pub(crate) deadline_ms: u64,
    pub(crate) progress: Option<UploadProgress>,
    pub(crate) reply: Sender<Result<SenderFile>>,
}

/// What an upload's new state asks of the driver.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Up on the servers: release it, so the host can own it.
    Release,
    /// Released: hand the caller its description.
    Answer(SenderFile),
    /// It did not go up.
    Fail(&'static str),
    /// Released with nobody waiting (the caller gave up meanwhile): its keys are ours alone,
    /// so it is taken back and deleted.
    Orphan(SenderDescription, Option<i64>),
    Nothing,
}

/// The step for an upload in `phase` (`None`: no caller waits for it) that is now `state`.
pub(crate) fn step(phase: Option<Phase>, state: UploadState) -> Step {
    match (phase, state) {
        (Some(Phase::Uploading), UploadState::Ready { .. }) => Step::Release,
        (Some(_), UploadState::Released { sender, expires }) => Step::Answer(SenderFile {
            description: sender.expose().to_owned(),
            expires_at: expires_ms(expires),
        }),
        (Some(_), UploadState::Failed { .. }) => {
            Step::Fail("the file servers did not take the file")
        }
        (Some(_), UploadState::Deleted) => Step::Fail("the upload was deleted"),
        (None, UploadState::Released { sender, expires }) => Step::Orphan(sender, expires),
        (Some(Phase::Releasing) | None, UploadState::Ready { .. })
        | (None, UploadState::Failed { .. } | UploadState::Deleted) => Step::Nothing,
    }
}

impl Driver {
    pub(crate) fn relay_upload(
        &mut self,
        name: String,
        staged: PathBuf,
        (deadline_ms, plan): (u64, ChunkPlan),
        progress: Option<UploadProgress>,
        reply: Sender<Result<SenderFile>>,
    ) {
        let request = SxRequest::UploadPlanned {
            name: name.clone(),
            path: staged.clone(),
            plan,
        };
        if let Err(e) = self.sx.request(request) {
            self.discard(&staged);
            let _ = reply.send(Err(Error::Simplex(e)));
            return;
        }
        let wait = RelayWait {
            staged,
            phase: Phase::Uploading,
            deadline_ms,
            progress,
            reply,
        };
        self.relays.insert(name, wait);
    }

    /// What became of an upload of this client's (`Event::Upload`).
    pub(crate) fn upload_told(&mut self, name: &str, state: UploadState) {
        let phase = self.relays.get(name).map(|w| w.phase);
        match step(phase, state) {
            Step::Release => {
                let release = SxRequest::ReleaseUpload {
                    name: name.to_owned(),
                };
                match self.sx.request(release) {
                    Ok(()) => {
                        if let Some(w) = self.relays.get_mut(name) {
                            w.phase = Phase::Releasing;
                        }
                    }
                    Err(e) => self.relay_done(name, Err(Error::Simplex(e))),
                }
            }
            Step::Answer(file) => self.relay_done(name, Ok(file)),
            Step::Fail(why) => self.relay_done(name, Err(Error::Transfer(why))),
            Step::Orphan(sender, expires) => self.reclaim(sender, expires),
            Step::Nothing => {}
        }
    }

    fn relay_done(&mut self, name: &str, result: Result<SenderFile>) {
        if let Some(w) = self.relays.remove(name) {
            self.discard(&w.staged);
            let _ = w.reply.send(result); // an error means the caller gave up
        }
    }

    /// The caller gave up on relay upload `name`: it is forgotten and taken off the servers.
    pub(crate) fn forget_relay(&mut self, name: &str) {
        if let Some(w) = self.relays.remove(name) {
            self.discard(&w.staged);
            let _ = self.sx.request(SxRequest::DeleteUpload {
                name: name.to_owned(),
            });
        }
    }

    /// Gives up every relay upload past its deadline.
    pub(crate) fn expire_relays(&mut self, now: u64) {
        let late: Vec<String> = (self.relays.iter())
            .filter(|(_, w)| now >= w.deadline_ms)
            .map(|(name, _)| name.clone())
            .collect();
        for name in late {
            if let Some(w) = self.relays.get(&name) {
                let _ = w.reply.send(Err(Error::Timeout("the upload")));
            }
            self.forget_relay(&name);
        }
    }

    /// Takes a released upload back from its `sender` description and deletes it from the
    /// servers: one the host refused, or one nobody waits for any more. Best effort.
    pub(crate) fn reclaim(&mut self, sender: SenderDescription, expires: Option<i64>) {
        let Ok(name) = fresh(RECLAIM_PREFIX) else {
            return;
        };
        let adopt = SxRequest::AdoptUpload {
            name: name.clone(),
            sender,
            file_name: "attachment".to_owned(),
            // Any size the description fits: the upload is only deleted.
            size: ATTACHMENT_SIZE_MAX,
            expires,
        };
        if self.sx.request(adopt).is_ok() {
            let _ = self.sx.request(SxRequest::DeleteUpload { name });
        }
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
