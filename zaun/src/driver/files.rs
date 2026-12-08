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
use super::state::{Delivery, DownloadWait, UploadProgress, UploadWait};
use crate::error::{Error, Result};
use crate::files;

impl Driver {
    /// Drops a staged upload: a file on disk, or the bytes in the WebAssembly runtime's
    /// file memory.
    pub(super) fn discard(&self, staged: &Path) {
        #[cfg(not(target_arch = "wasm32"))]
        files::discard(staged);
        #[cfg(target_arch = "wasm32")]
        drop(self.sx.0.files_take(staged));
    }

    /// Checks a received file against the attachment's size and hash: natively it then moves
    /// into `dest`; in WebAssembly it stays in file memory, where the caller takes it.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::unused_self, reason = "the WebAssembly build needs the client")]
    fn deliver(&self, received: &Path, a: &Attachment, dest: &Path) -> Result<PathBuf> {
        files::deliver(received, a, dest)
    }

    #[cfg(target_arch = "wasm32")]
    fn deliver(&self, received: &Path, a: &Attachment, _dest: &Path) -> Result<PathBuf> {
        let ok = self.sx.0.files_with(received, |bytes| {
            bytes.len() as u64 == a.size
                && zaun_community_protocol::crypto::content_hash(bytes).as_slice()
                    == a.sha3_256.as_slice()
        });
        match ok {
            Some(true) => Ok(received.to_owned()),
            Some(false) => {
                drop(self.sx.0.files_take(received));
                Err(Error::Transfer(
                    "the file does not match the attachment's size and hash",
                ))
            }
            None => Err(Error::Transfer("the file is no longer in memory")),
        }
    }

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
        progress: Option<UploadProgress>,
        reply: Sender<Result<AttachmentId>>,
    ) {
        let Some(friend) = self.host_of(community) else {
            self.discard(&staged);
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
            self.discard(&staged);
            let _ = reply.send(Err(Error::Simplex(e)));
            return;
        }
        self.uploads.insert(
            id,
            UploadWait {
                friend,
                staged,
                progress,
                reply,
            },
        );
    }

    pub(crate) fn expect(&mut self, community: CommunityId, attachment: Attachment, to: Delivery) {
        let Some(friend) = self.host_of(community) else {
            to.fail(Error::UnknownCommunity);
            return;
        };
        self.downloads.insert(
            attachment.attachment_id,
            DownloadWait {
                friend,
                community,
                percent: None,
                attachment,
                to,
                item: None,
            },
        );
    }

    pub(crate) fn forget(&mut self, id: AttachmentId) {
        if let Some(u) = self.uploads.remove(&id) {
            self.discard(&u.staged);
        }
        let Some(d) = self.downloads.remove(&id) else {
            return;
        };
        // Its reader gave up, and a stream the offer started waits for a reader until taken.
        if let (Delivery::Stream(_), Some(item)) = (&d.to, d.item) {
            let chat = ChatRef::Direct(d.friend);
            let _ = self.sx.request(SxRequest::CancelFile { chat, item }); // closed: nothing runs
        }
    }

    /// The host's verdict on an upload (`attachment.updated` on this member's stream).
    pub(crate) fn upload_settled(&mut self, a: &Attachment) {
        let Some(u) = self.uploads.remove(&a.attachment_id) else {
            return;
        };
        self.discard(&u.staged);
        let result = if a.availability == Availability::Stored {
            Ok(a.attachment_id)
        } else {
            Err(Error::Transfer(files::failure_text(a.failure)))
        };
        let _ = u.reply.send(result);
    }

    /// Accepts only the host's offer of a file this client asked for, with its size.
    pub(crate) fn file_offered(&mut self, friend: i64, item: i64, text: &str, size: u64) {
        if self.image_offered(friend, item, text, size) {
            return;
        }
        let Some(id) = parse_caption(text) else {
            return;
        };
        let Some(d) = self.downloads.get_mut(&id) else {
            return;
        };
        if d.friend != friend || d.item.is_some() || d.attachment.size != size {
            return;
        }
        let chat = ChatRef::Direct(friend);
        let request = match &d.to {
            Delivery::File { .. } => SxRequest::ReceiveFile { chat, item },
            Delivery::Stream(_) => SxRequest::StreamFile { chat, item },
        };
        match self.sx.request(request) {
            Ok(()) => {
                d.item = Some(item);
                if let Delivery::Stream(reply) = &d.to {
                    let _ = reply.send(Ok((friend, item))); // the caller gave up
                }
            }
            Err(e) => {
                if let Some(d) = self.downloads.remove(&id) {
                    d.to.fail(Error::Simplex(e));
                }
            }
        }
    }

    pub(super) fn download_of(&self, friend: i64, item: i64) -> Option<AttachmentId> {
        self.downloads
            .iter()
            .find(|(_, d)| d.friend == friend && d.item == Some(item))
            .map(|(id, _)| *id)
    }

    pub(crate) fn file_arrived(&mut self, friend: i64, item: i64, path: &Path) {
        if self.image_arrived(friend, item, path) {
            return;
        }
        let Some(d) = self
            .download_of(friend, item)
            .and_then(|id| self.downloads.remove(&id))
        else {
            return;
        };
        // A stream's file is never whole here: its reader checks it.
        if let Delivery::File { dest, reply } = d.to {
            let _ = reply.send(self.deliver(path, &d.attachment, &dest));
        }
    }

    pub(crate) fn file_failed(&mut self, friend: i64, item: i64) {
        if self.image_failed(friend, item) {
            return;
        }
        if let Some(d) = self
            .download_of(friend, item)
            .and_then(|id| self.downloads.remove(&id))
        {
            d.to.fail(Error::Transfer("the download failed"));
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
                self.discard(&u.staged);
            }
            return;
        }
        if let Some(u) = self.uploads.remove(&id) {
            self.discard(&u.staged);
            let _ = u.reply.send(Err(Error::Transfer("the upload failed")));
        }
    }
}

impl Delivery {
    fn fail(self, e: Error) {
        // An error means the caller gave up.
        match self {
            Self::File { reply, .. } => drop(reply.send(Err(e))),
            Self::Stream(reply) => drop(reply.send(Err(e))),
        }
    }
}
