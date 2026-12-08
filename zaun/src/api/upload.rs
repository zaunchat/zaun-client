//! Uploading an attachment (specification §8.5): relay-only by default, the file put on the XFTP servers once and the host handed its sender description; or kept, the bytes sent to the host as a SimpleX file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use zaun_community_protocol::command::attachment::{SenderFile, Upload};
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId};

use crate::client::Client;
use crate::driver::Request;
use crate::error::{Error, Result};
use crate::files;
use crate::upload::{self, UploadOptions};

impl Client {
    /// Uploads the file at `path` to `channel` under its own name and a media type guessed
    /// from its extension, as `options` say (relay-only unless kept). Returns once the host
    /// has it; post it with [`send_with_attachments`](Self::send_with_attachments) before it
    /// expires.
    ///
    /// This client's file servers must all be ones the host downloads from
    /// ([`CommunityData::attachments`](crate::CommunityData::attachments)); otherwise nothing
    /// is sent.
    ///
    /// # Errors
    /// The file is larger than the host takes, would go to a file server the host does not
    /// download from, or is to be kept by a host that keeps no files; a hint out of bounds;
    /// the host refused (no `ATTACH_FILES` or `KEEP_FILES`, too large, quota full, a file
    /// server it does not use); the transfer failed or timed out (with the host's reason when
    /// it gave one); or the file could not be read.
    pub(crate) fn upload(
        &self,
        community: CommunityId,
        channel: ChannelId,
        path: impl AsRef<Path>,
        options: &UploadOptions,
    ) -> Result<AttachmentId> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map_or_else(|| "attachment".to_owned(), files::safe_name);
        let mime = files::guess_mime(&name);
        if let Some(offer) = self.host_attachments(&community) {
            let size = std::fs::metadata(path)
                .map_err(|e| Error::Store(format!("upload: {}", e.kind())))?
                .len();
            files::check_upload(self.upload_servers(), &offer, size, options.keeps())?;
        }
        let staged = files::stage(&self.inner_dir(), path)?;
        self.upload_staged(community, channel, staged, (&name, mime), options)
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
        (name, data): (&str, &[u8]),
        options: &UploadOptions,
    ) -> Result<AttachmentId> {
        let name = files::safe_name(name);
        let mime = files::guess_mime(&name);
        if let Some(offer) = self.host_attachments(&community) {
            let size = data.len() as u64;
            files::check_upload(self.upload_servers(), &offer, size, options.keeps())?;
        }
        let staged = files::stage_bytes(&self.inner_dir(), data)?;
        self.upload_staged(community, channel, staged, (&name, mime), options)
    }

    /// Declares a staged file to the host, relay-only or kept.
    fn upload_staged(
        &self,
        community: CommunityId,
        channel: ChannelId,
        (staged, size, hash): (PathBuf, u64, [u8; 32]),
        (name, mime): (&str, &str),
        options: &UploadOptions,
    ) -> Result<AttachmentId> {
        let body = match upload::declared(name, (size, hash), mime, options) {
            Ok(b) => b,
            Err(e) => {
                files::discard(&staged);
                return Err(e);
            }
        };
        if options.keeps() {
            self.upload_kept(community, channel, staged, body)
        } else {
            self.upload_relay(community, channel, staged, body)
        }
    }

    /// The file goes up to the file servers first; the host then gets its description.
    fn upload_relay(
        &self,
        community: CommunityId,
        channel: ChannelId,
        staged: PathBuf,
        body: Upload,
    ) -> Result<AttachmentId> {
        let name = match crate::driver::relay_name() {
            Ok(n) => n,
            Err(e) => {
                files::discard(&staged);
                return Err(e);
            }
        };
        let wait = self.transfer_timeout();
        let deadline_ms = self.now_ms().saturating_add(ms(wait));
        let plan = files::chunk_plan(&body.mime);
        let made = self.ask(
            |reply| Request::RelayUpload {
                name: name.clone(),
                staged,
                deadline_ms,
                plan,
                progress: None,
                reply,
            },
            wait,
            "the upload",
        );
        let file: SenderFile = match made {
            Ok(f) => f,
            Err(e) => {
                self.send_request(Request::ForgetRelay(name));
                return Err(e);
            }
        };
        let kept = file.clone();
        let declared = upload::described(body, file)
            .and_then(|body| self.command(community, Some(channel), body));
        match declared {
            Ok(uploading) => Ok(uploading.attachment_id),
            // A refusal leaves the file to nobody: take it off the servers. Anything else
            // (no answer) may have reached the host, which may hold it now.
            // (An answer that did not decode is `Protocol`: the host may hold it.)
            Err(e @ (Error::Refused { .. } | Error::Transfer(_) | Error::UnknownCommunity)) => {
                self.send_request(Request::Reclaim(kept));
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    /// The host is told of the file, then sent its bytes, and stores them.
    fn upload_kept(
        &self,
        community: CommunityId,
        channel: ChannelId,
        staged: PathBuf,
        body: Upload,
    ) -> Result<AttachmentId> {
        let uploading = match self.command(community, Some(channel), body) {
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
                progress: None,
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
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
