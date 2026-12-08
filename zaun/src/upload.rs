//! How an attachment goes up: relay-only by default (the file servers keep it until they drop it), or kept on the host, with media hints for readers' placeholders.

use zaun_community_protocol::command::Validate;
use zaun_community_protocol::command::attachment::{SenderFile, Upload};
use zaun_community_protocol::command::object::{Attachment, Availability, MediaHints};
use zaun_community_protocol::limits::ATTACHMENT_DESCRIPTION_MAX;

use crate::error::{Error, Result};

/// What an upload asks of the host besides its bytes.
///
/// By default an upload is relay-only: this client puts the file on the XFTP servers and
/// hands the host only the upload's sender description, so the host never holds the bytes
/// and readers can fetch the file until the servers drop it (`relay_ttl_s` in the host's
/// welcome). [`keep`](Self::keep) sends the bytes to the host instead, which stores them for
/// good; it needs `KEEP_FILES` in the channel and a host that keeps files at all.
///
/// Media hints are what readers lay out a placeholder with before the file loads. A picture's
/// `preview` is a [ThumbHash](https://evanw.github.io/thumbhash/) of at most 64 bytes, which
/// the application computes (the web app does, from the decoded picture) and passes in: this
/// crate does not decode media.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UploadOptions {
    pub(crate) keep: bool,
    pub(crate) media: MediaHints,
}

impl UploadOptions {
    /// A relay-only upload without hints.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps the file on the host for good (`KEEP_FILES`); `false` (the default) leaves it on
    /// the file servers only.
    #[must_use]
    pub const fn keep(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }

    /// The picture's or video's size in pixels (1 to 16 384 each).
    #[must_use]
    pub const fn size(mut self, width: u32, height: u32) -> Self {
        self.media.width = Some(width);
        self.media.height = Some(height);
        self
    }

    /// A video's or a sound's length, ms.
    #[must_use]
    pub const fn duration_ms(mut self, ms: u32) -> Self {
        self.media.duration_ms = Some(ms);
        self
    }

    /// A ThumbHash of the picture or the video's poster (1 to 64 bytes), computed by the
    /// application.
    #[must_use]
    pub fn preview(mut self, thumbhash: impl Into<Vec<u8>>) -> Self {
        self.media.preview = Some(thumbhash.into());
        self
    }

    /// All the media hints at once.
    #[must_use]
    pub fn media(mut self, media: MediaHints) -> Self {
        self.media = media;
        self
    }

    /// Whether the file is kept on the host.
    #[must_use]
    pub const fn keeps(&self) -> bool {
        self.keep
    }

    /// The media hints.
    #[must_use]
    pub const fn hints(&self) -> &MediaHints {
        &self.media
    }
}

/// The `attachment.upload` body of a file, checked before anything goes up: its name, size,
/// media type and hints. A relay-only one still needs its [`described`] file.
///
/// # Errors
/// [`Error::Protocol`] naming the field the host would refuse.
pub(crate) fn declared(
    name: &str,
    (size, hash): (u64, [u8; 32]),
    mime: &str,
    options: &UploadOptions,
) -> Result<Upload> {
    let body = Upload {
        name: name.to_owned(),
        size,
        mime: mime.to_owned(),
        sha3_256: hash.to_vec(),
        // Checked as a kept upload, which needs no description yet.
        keep: true,
        file: None,
        media: options.media.clone(),
    };
    body.validate()
        .map_err(|e| Error::Protocol(format!("attachment.upload: {e}")))?;
    Ok(Upload {
        keep: options.keep,
        ..body
    })
}

/// A relay-only body with the upload's sender description.
///
/// # Errors
/// [`Error::Transfer`] when the description is larger than the host takes.
pub(crate) fn described(body: Upload, file: SenderFile) -> Result<Upload> {
    if file.description.len() > ATTACHMENT_DESCRIPTION_MAX {
        return Err(Error::Transfer(
            "the file's description is larger than the host takes",
        ));
    }
    Ok(Upload {
        keep: false,
        file: Some(file),
        ..body
    })
}

/// `expires` as the SimpleX client tells it (epoch seconds) in ms, as the protocol has it.
#[must_use]
pub(crate) fn expires_ms(expires: Option<i64>) -> Option<u64> {
    expires
        .and_then(|s| u64::try_from(s).ok())
        .map(|s| s.saturating_mul(1_000))
}

/// The bytes of a file of `size` that `sent` of `total` stand for: a relay upload counts its
/// encrypted bytes, a little more than the file's. Short of `size` until `sent` is `total`.
#[must_use]
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "JS callers hear progress; native ones do not yet")
)]
pub(crate) fn sent_of(sent: u64, total: u64, size: u64) -> u64 {
    if total == 0 {
        return 0;
    }
    let share = u128::from(sent.min(total)) * u128::from(size) / u128::from(total);
    u64::try_from(share).unwrap_or(size)
}

/// Whether `a` can no longer be downloaded because it expired: the host said so, or a
/// relay-only attachment's `expires_at` is past at `now_ms`.
#[must_use]
#[cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "the native `Attachment` asks it; JS works it out itself"
    )
)]
pub(crate) fn is_expired(a: &Attachment, now_ms: u64) -> bool {
    match a.availability {
        Availability::Expired => true,
        Availability::Relay => a.expires_at.is_some_and(|at| now_ms >= at),
        Availability::Stored | Availability::Removed | Availability::Failed => false,
    }
}

#[cfg(test)]
#[path = "upload_tests.rs"]
mod tests;
