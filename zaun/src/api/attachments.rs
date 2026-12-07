//! Attachments: post uploaded files, download one (specification §8.5); uploads are in `upload.rs`.
//!
//! A download travels as an ordinary SimpleX file over the same post-quantum connection; XFTP
//! encrypts each file with a fresh symmetric key that only travels inside that connection.

use std::path::{Path, PathBuf};

use serde_json::json;
use zaun_community_protocol::command::attachment;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Attachment;
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};

use crate::client::Client;
use crate::driver::Request;
use crate::error::{Error, Result};

impl Client {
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

    /// Keeps attachment `id` (a relay-only one of a message in `channel`) on the host for good;
    /// answers it as the host has it now (`relay` while the host fetches it). Everyone who
    /// reads the channel later hears [`Event::AttachmentUpdate`](crate::Event::AttachmentUpdate)
    /// with it `stored`, or this member alone with why keeping it failed.
    ///
    /// # Errors
    /// The host refused (no `KEEP_FILES`, `no_storage`, expired already) or did not answer.
    pub(crate) fn keep_attachment(
        &self,
        community: CommunityId,
        channel: ChannelId,
        id: AttachmentId,
    ) -> Result<Attachment> {
        let body = attachment::Keep { attachment_id: id };
        self.command(community, Some(channel), body)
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
