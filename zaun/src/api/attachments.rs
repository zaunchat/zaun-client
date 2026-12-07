//! Attachments: upload a file, post it, download one (specification §8.5).
//!
//! The bytes travel as an ordinary SimpleX file over the same post-quantum connection; XFTP
//! encrypts each file with a fresh symmetric key that only travels inside that connection.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use zaun_community_protocol::command::attachment;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Attachment;
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};

use crate::client::Client;
use crate::driver::Request;
use crate::error::{Error, Result};
use crate::files;

impl Client {
    /// Uploads the file at `path` to `channel` under its own name and a media type guessed
    /// from its extension. Returns once the host has stored it; post it with
    /// [`send_with_attachments`](Self::send_with_attachments) within 24 hours.
    ///
    /// This client's file servers must all be ones the host downloads from
    /// ([`CommunityData::attachments`](crate::CommunityData::attachments)); otherwise nothing
    /// is sent.
    ///
    /// # Errors
    /// The file is larger than the host takes or would go to a file server the host does not
    /// download from; the host refused (no `ATTACH_FILES`, too large, quota full, no file
    /// server); the transfer failed or timed out (with the host's reason when it gave one);
    /// or the file could not be read.
    pub(crate) fn upload(
        &self,
        community: CommunityId,
        channel: ChannelId,
        path: impl AsRef<Path>,
    ) -> Result<AttachmentId> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| "attachment".to_owned(), files::safe_name);
        let mime = files::guess_mime(&name);
        self.upload_as(community, channel, path, &name, mime)
    }

    /// [`upload`](Self::upload) with the name and media type given.
    ///
    /// # Errors
    /// As [`upload`](Self::upload).
    pub(crate) fn upload_as(
        &self,
        community: CommunityId,
        channel: ChannelId,
        path: impl AsRef<Path>,
        name: &str,
        mime: &str,
    ) -> Result<AttachmentId> {
        let path = path.as_ref();
        // Only when the host said what it takes: otherwise its answer decides.
        let offer = self.host_attachments(&community);
        if let Some(offer) = offer {
            let size = std::fs::metadata(path)
                .map_err(|e| Error::Store(format!("upload: {}", e.kind())))?
                .len();
            files::check_upload(self.upload_servers(), &offer, size)?;
        }
        let staged = files::stage(&self.inner_dir(), path)?;
        self.upload_staged(community, channel, staged, name, mime)
    }

    /// [`upload`](Self::upload) of `data` under `name` (made safe), its media type guessed
    /// from the name.
    ///
    /// # Errors
    /// As [`upload`](Self::upload).
    pub(crate) fn upload_bytes(
        &self,
        community: CommunityId,
        channel: ChannelId,
        name: &str,
        data: &[u8],
    ) -> Result<AttachmentId> {
        let name = files::safe_name(name);
        let mime = files::guess_mime(&name);
        if let Some(offer) = self.host_attachments(&community) {
            files::check_upload(self.upload_servers(), &offer, data.len() as u64)?;
        }
        let staged = files::stage_bytes(&self.inner_dir(), data)?;
        self.upload_staged(community, channel, staged, &name, mime)
    }

    /// Declares a staged file to the host and sends it.
    fn upload_staged(
        &self,
        community: CommunityId,
        channel: ChannelId,
        (staged, size, hash): (PathBuf, u64, [u8; 32]),
        name: &str,
        mime: &str,
    ) -> Result<AttachmentId> {
        let declared = self.command(
            community,
            Some(channel),
            attachment::Upload {
                name: name.to_owned(),
                size,
                mime: mime.to_owned(),
                sha3_256: hash.to_vec(),
                keep: true,
                file: None,
                media: zaun_community_protocol::command::object::MediaHints::default(),
            },
        );
        let uploading = match declared {
            Ok(u) => u,
            Err(e) => {
                files::discard(&staged);
                return Err(e);
            }
        };
        let id = uploading.attachment_id;
        let left = uploading.expires_at.saturating_sub(self.now_ms()) + 30_000;
        let wait = Duration::from_millis(left).min(self.transfer_timeout());
        let result = self.ask(
            |reply| Request::Upload {
                community,
                id,
                staged,
                reply,
            },
            wait,
            "the upload",
        );
        if result.is_err() {
            self.send_request(Request::Forget(id));
        }
        result
    }

    /// Posts `content` in `channel` with `attachments` (up to 10 of this member's stored
    /// uploads to that channel).
    ///
    /// # Errors
    /// The host refused (no `ATTACH_FILES`, an upload not stored or already posted).
    pub(crate) fn send_with_attachments(
        &self,
        community: CommunityId,
        channel: ChannelId,
        content: &str,
        attachments: &[AttachmentId],
    ) -> Result<message::Sent> {
        let ids: Vec<String> = attachments.iter().map(AttachmentId::to_b64).collect();
        let body = json!({ "content": content, "attachments": ids });
        self.command_json::<message::Send>(community, Some(channel), body)
    }

    /// Downloads `attachment` (from a message in `channel`) into the folder `dest`, checks its
    /// size and SHA3-256, and returns where it was saved (its name made safe; prefixed with
    /// the attachment id when that name is taken).
    ///
    /// # Errors
    /// The host refused (cannot read that message, too many downloads at once), the file did
    /// not match, or the transfer failed or timed out.
    pub(crate) fn download(
        &self,
        community: CommunityId,
        channel: ChannelId,
        attachment: &Attachment,
        dest: impl AsRef<Path>,
    ) -> Result<PathBuf> {
        let dest = dest.as_ref().to_owned();
        std::fs::create_dir_all(&dest)
            .map_err(|e| Error::Store(format!("download folder: {}", e.kind())))?;
        let id = attachment.attachment_id;
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send_request(Request::Expect {
            community,
            attachment: Box::new(attachment.clone()),
            dest,
            reply: tx,
        });
        let answer = self.command(
            community,
            Some(channel),
            attachment::Download { attachment_id: id },
        );
        match answer {
            Ok(a) if a.sha3_256 == attachment.sha3_256 && a.size == attachment.size => {}
            Ok(_) => {
                self.send_request(Request::Forget(id));
                return Err(Error::Transfer(
                    "the host's attachment differs from the message's",
                ));
            }
            Err(e) => {
                self.send_request(Request::Forget(id));
                return Err(e);
            }
        }
        rx.recv_timeout(self.transfer_timeout()).map_err(|e| {
            self.send_request(Request::Forget(id));
            match e {
                crossbeam_channel::RecvTimeoutError::Timeout => Error::Timeout("the download"),
                crossbeam_channel::RecvTimeoutError::Disconnected => Error::Closed,
            }
        })?
    }
}
