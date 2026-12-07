//! What an attachment says of itself (how long it can be fetched, its media hints) and keeping a relay-only one for good.

use zaun_community_protocol::command::object::{Attachment as AttachmentData, Availability};

use crate::error::Result;
use crate::objects::{Attachment, Message};

impl Attachment {
    /// How the host holds it: `Stored` (kept for good), `Relay` (on the file servers until
    /// [`expires_at`](Self::expires_at)), `Expired`, `Removed` or `Failed`.
    #[must_use]
    pub fn availability(&self) -> Availability {
        self.data().availability
    }

    /// A relay-only attachment's end, ms since the epoch; `None` for a kept one.
    #[must_use]
    pub fn expires_at(&self) -> Option<u64> {
        self.data().expires_at
    }

    /// Whether it can no longer be downloaded because it expired, at `now_ms`.
    #[must_use]
    pub fn is_expired_at(&self, now_ms: u64) -> bool {
        crate::upload::is_expired(self.data(), now_ms)
    }

    /// [`is_expired_at`](Self::is_expired_at) now, by the client's clock.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.is_expired_at(self.message().channel.community.client.now_ms())
    }

    /// The uploader's word for its width in pixels. A hint for a placeholder only: the host
    /// never sees a relay-only file, so use the decoded file's own size once it loads.
    #[must_use]
    pub fn width(&self) -> Option<u32> {
        self.data().media.width
    }

    /// The uploader's word for its height in pixels; a hint only, as [`width`](Self::width).
    #[must_use]
    pub fn height(&self) -> Option<u32> {
        self.data().media.height
    }

    /// The uploader's word for a video's or a sound's length, ms; a hint only.
    #[must_use]
    pub fn duration_ms(&self) -> Option<u32> {
        self.data().media.duration_ms
    }

    /// A ThumbHash of the picture or the video's poster (at most 64 bytes) to show blurred
    /// while it loads; a hint only.
    #[must_use]
    pub fn preview(&self) -> Option<&[u8]> {
        self.data().media.preview.as_deref()
    }

    /// Keeps this relay-only attachment on the host for good (`KEEP_FILES` in the channel),
    /// and answers it as the host has it now (`Relay` while the host fetches it). Then
    /// everyone who reads the channel hears
    /// [`Event::AttachmentUpdate`](crate::Event::AttachmentUpdate) with it `Stored`, or this
    /// member alone with why keeping it failed.
    ///
    /// # Errors
    /// The host refused (no `KEEP_FILES`, a host that keeps no files: `no_storage`, expired
    /// already) or did not answer.
    pub fn keep(&self) -> Result<AttachmentData> {
        let channel = &self.message().channel;
        let c = &channel.community;
        c.client.keep_attachment(c.id, channel.id, self.id())
    }
}

impl Message {
    /// Takes an attachment's new record ([`Event::AttachmentUpdate`](crate::Event::AttachmentUpdate))
    /// when it is one of this message's: kept for good, it is `Stored` and no longer expires.
    /// Answers whether it was.
    pub fn apply_attachment(&mut self, update: &AttachmentData) -> bool {
        apply(&mut self.attachments, update)
    }
}

/// Replaces the record of `update`'s attachment in `list`, if there.
pub(crate) fn apply(list: &mut [AttachmentData], update: &AttachmentData) -> bool {
    let Some(a) = list
        .iter_mut()
        .find(|a| a.attachment_id == update.attachment_id)
    else {
        return false;
    };
    a.clone_from(update);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaun_community_protocol::command::object::MediaHints;
    use zaun_community_protocol::ids::AttachmentId;

    fn record(id: u8, availability: Availability, expires_at: Option<u64>) -> AttachmentData {
        AttachmentData {
            attachment_id: AttachmentId::from_bytes([id; 16]),
            name: "a.png".into(),
            size: 1,
            mime: "image/png".into(),
            sha3_256: vec![0; 32],
            availability,
            expires_at,
            failure: None,
            media: MediaHints {
                width: Some(2),
                height: Some(3),
                ..MediaHints::default()
            },
        }
    }

    #[test]
    fn a_kept_update_makes_the_message_attachment_stored_and_unexpiring() {
        let mut list = vec![
            record(1, Availability::Relay, Some(10)),
            record(2, Availability::Relay, Some(20)),
        ];
        let kept = record(2, Availability::Stored, None);
        assert!(apply(&mut list, &kept));
        assert_eq!(list[1].availability, Availability::Stored);
        assert_eq!(list[1].expires_at, None);
        assert!(!crate::upload::is_expired(&list[1], u64::MAX));
        assert_eq!(list[0].availability, Availability::Relay, "others stay");
        assert!(!apply(&mut list, &record(9, Availability::Stored, None)));
    }
}
