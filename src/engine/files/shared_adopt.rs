//! AdoptUpload and ReleaseUpload: a file put up once by one client and handed to another with its sender description, which then sends it to friends (`FADD`) and deletes it (`FDEL`) as if it had made the upload.

use crate::types::Event;
use crate::types::model::{SenderDescription, UploadState};
use std::sync::atomic::Ordering;

use super::shared::{Phase, SharedUpload};
use super::store::size_allowed;
use super::transfers::FileKey;
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;
use crate::xftp::description::{FileDescription, Party};
use crate::xftp::{MAX_HEADER_LEN, encrypted_size};

/// What `Request::AdoptUpload` carries.
pub(crate) struct Adopt {
    pub(crate) sender: SenderDescription,
    pub(crate) file_name: String,
    pub(crate) size: u64,
    pub(crate) expires: Option<i64>,
}

impl<A: AgentPort> Engine<A> {
    pub(crate) fn adopt_upload(&mut self, name: &str, a: Adopt) -> Result<()> {
        if self.files.servers.is_empty() {
            return Err(fail(Code::RequestFailed, "no file server"));
        }
        self.check_adopted(&a)?;
        if let Some(rec) = self.shared_upload(name)? {
            match &rec.phase {
                Phase::Ready {
                    sender, expires, ..
                } if sender == a.sender.expose() => {
                    let state = UploadState::Ready { expires: *expires };
                    let name = name.to_owned();
                    self.emit(Event::Upload { name, state });
                    return Ok(());
                }
                Phase::Ready { .. } | Phase::Uploading | Phase::Failed(_) => {
                    self.drop_shared(name, rec, "the upload was replaced")?;
                }
            }
        }
        let rec = SharedUpload {
            id: 0,
            source: std::path::PathBuf::new(),
            file_name: a.file_name,
            size: a.size,
            phase: Phase::Ready {
                sender: a.sender.expose().to_owned(),
                spare: Vec::new(),
                expires: a.expires,
                adding: false,
            },
            waiting: Vec::new(),
            made_ms: self.clock.wall_ms(),
            adopted: true,
        };
        self.save_shared(name, &rec)?;
        let state = UploadState::Ready { expires: a.expires };
        let name = name.to_owned();
        self.emit(Event::Upload { name, state });
        Ok(())
    }

    /// A sender's description of a file no larger than `size` allows, on servers of this
    /// client's list only, under a plain file name.
    fn check_adopted(&self, a: &Adopt) -> Result<()> {
        let refused = |why: &str| fail(Code::RequestFailed, why);
        size_allowed(a.size)?;
        let bad_name = a.file_name.is_empty()
            || a.file_name.len() > 255
            || a.file_name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'));
        if bad_name {
            return Err(refused("not a plain file name"));
        }
        let fd = FileDescription::parse_valid(a.sender.expose())
            .map_err(|e| refused(&format!("bad file description: {e}")))?;
        if fd.party != Party::Sender || fd.redirect.is_some() {
            return Err(refused("not a sender's file description"));
        }
        if fd.size > encrypted_size(a.size.saturating_add(MAX_HEADER_LEN)) {
            return Err(refused("file description does not fit the file"));
        }
        let replicas = fd.chunks.iter().flat_map(|c| &c.replicas);
        if !replicas.clone().all(|r| self.files.knows(&r.server)) || fd.chunks.is_empty() {
            return Err(refused("file server not approved"));
        }
        Ok(())
    }

    pub(crate) fn release_upload(&mut self, name: &str) -> Result<()> {
        let rec = self
            .shared_upload(name)?
            .ok_or_else(|| fail(Code::RequestFailed, "no upload of that name"))?;
        // A job still running (the upload, or recipients being added) stops; nothing is
        // deleted from the servers.
        if let Some(active) = self.files.active.remove(&FileKey::shared(rec.id)) {
            active.cancel.store(true, Ordering::Relaxed);
            self.files.shared.remove(&rec.id);
        }
        self.forget_shared(name)?;
        self.fail_waiting(&rec.waiting, "the upload was released");
        if let Phase::Ready {
            sender, expires, ..
        } = rec.phase
        {
            let state = UploadState::Released {
                sender: SenderDescription::new(sender),
                expires,
            };
            let name = name.to_owned();
            self.emit(Event::Upload { name, state });
        }
        Ok(())
    }
}
