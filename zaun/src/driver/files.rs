//! Attachment transfers (specification §8.5): uploads sent as SimpleX files with the
//! `zaun-attachment:<id>` caption, and downloads received the same way, checked against the
//! attachment's size and SHA3-256 before they reach the application.

use std::path::{Path, PathBuf};

use crossbeam_channel::Sender;
use simplex_client::{ChatRef, Request as SxRequest, types::FileKind};
use zaun_community_protocol::command::attachment::{caption, parse_caption};
use zaun_community_protocol::command::object::{Attachment, Availability};
use zaun_community_protocol::ids::{AttachmentId, CommunityId};

use super::run::Driver;
use super::state::{DownloadWait, UploadWait};
use crate::error::{Error, Result};
use crate::files;

impl Driver {
    fn host_of(&self, community: CommunityId) -> Option<i64> {
        self.links
            .values()
            .find(|l| l.community == Some(community))
            .map(|l| l.friend)
    }

    pub(crate) fn upload(
        &mut self,
        community: CommunityId,
        id: AttachmentId,
        staged: PathBuf,
        reply: Sender<Result<AttachmentId>>,
    ) {
        let Some(friend) = self.host_of(community) else {
            files::discard(&staged);
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        };
        let request = SxRequest::SendFile {
            chat: ChatRef::Direct(friend),
            path: staged.clone(),
            kind: FileKind::File,
            preview: None,
            duration: None,
            text: caption(id),
        };
        if let Err(e) = self.sx.request(request) {
            files::discard(&staged);
            let _ = reply.send(Err(Error::Simplex(e)));
            return;
        }
        self.uploads.insert(
            id,
            UploadWait {
                friend,
                staged,
                reply,
            },
        );
    }

    pub(crate) fn expect(
        &mut self,
        community: CommunityId,
        attachment: Attachment,
        dest: PathBuf,
        reply: Sender<Result<PathBuf>>,
    ) {
        let Some(friend) = self.host_of(community) else {
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        };
        self.downloads.insert(
            attachment.attachment_id,
            DownloadWait {
                friend,
                attachment,
                dest,
                reply,
                item: None,
            },
        );
    }

    pub(crate) fn forget(&mut self, id: AttachmentId) {
        if let Some(u) = self.uploads.remove(&id) {
            files::discard(&u.staged);
        }
        self.downloads.remove(&id);
    }

    /// The host's verdict on an upload (`attachment.updated` on this member's stream).
    pub(crate) fn upload_settled(&mut self, a: &Attachment) {
        let Some(u) = self.uploads.remove(&a.attachment_id) else {
            return;
        };
        files::discard(&u.staged);
        let result = if a.availability == Availability::Stored {
            Ok(a.attachment_id)
        } else {
            Err(Error::Transfer("the host did not keep the file"))
        };
        let _ = u.reply.send(result);
    }

    /// Accepts only the host's offer of a file this client asked for, with its size.
    pub(crate) fn file_offered(&mut self, friend: i64, item: i64, text: &str, size: u64) {
        let Some(id) = parse_caption(text) else {
            return;
        };
        let Some(d) = self.downloads.get_mut(&id) else {
            return;
        };
        if d.friend != friend || d.item.is_some() || d.attachment.size != size {
            return;
        }
        let request = SxRequest::ReceiveFile {
            chat: ChatRef::Direct(friend),
            item,
        };
        match self.sx.request(request) {
            Ok(()) => d.item = Some(item),
            Err(e) => {
                if let Some(d) = self.downloads.remove(&id) {
                    let _ = d.reply.send(Err(Error::Simplex(e)));
                }
            }
        }
    }

    fn download_of(&self, friend: i64, item: i64) -> Option<AttachmentId> {
        self.downloads
            .iter()
            .find(|(_, d)| d.friend == friend && d.item == Some(item))
            .map(|(id, _)| *id)
    }

    pub(crate) fn file_arrived(&mut self, friend: i64, item: i64, path: &Path) {
        let Some(d) = self
            .download_of(friend, item)
            .and_then(|id| self.downloads.remove(&id))
        else {
            return;
        };
        let result = files::deliver(path, &d.attachment, &d.dest);
        let _ = d.reply.send(result);
    }

    pub(crate) fn file_failed(&mut self, friend: i64, item: i64) {
        if let Some(d) = self
            .download_of(friend, item)
            .and_then(|id| self.downloads.remove(&id))
        {
            let _ = d.reply.send(Err(Error::Transfer("the download failed")));
        }
    }

    /// An upload's transfer ended. Once sent, the staged copy is no longer needed; the
    /// host's verdict still decides the answer.
    pub(crate) fn file_sent(&mut self, friend: i64, text: &str, ok: bool) {
        let Some(id) = parse_caption(text) else {
            return;
        };
        if ok {
            if let Some(u) = self.uploads.get(&id).filter(|u| u.friend == friend) {
                files::discard(&u.staged);
            }
            return;
        }
        if let Some(u) = self.uploads.remove(&id) {
            files::discard(&u.staged);
            let _ = u.reply.send(Err(Error::Transfer("the upload failed")));
        }
    }
}
