//! Transfer progress: a received file's `Receiving { percent }` as bytes of the attachment, reported once per change; an upload's handed to whoever waits for it.

use zaun_community_protocol::command::attachment::parse_caption;

use super::relay::Phase;
use super::run::Driver;
use crate::event::Event;

/// The bytes of a file of `size` that `percent` (capped at 100) stands for.
#[must_use]
pub(crate) fn received(size: u64, percent: u8) -> u64 {
    // At most 1 GiB × 100: no overflow.
    size.saturating_mul(u64::from(percent.min(100))) / 100
}

impl Driver {
    pub(crate) fn file_progress(&mut self, friend: i64, item: i64, percent: u8) {
        let Some(id) = self.download_of(friend, item) else {
            return;
        };
        let Some(d) = self.downloads.get_mut(&id) else {
            return;
        };
        if d.percent == Some(percent) {
            return;
        }
        d.percent = Some(percent);
        let total = d.attachment.size;
        let event = Event::DownloadProgress {
            community: d.community,
            attachment: id,
            received: received(total, percent),
            total,
        };
        self.emit(event);
    }

    /// A relay upload's encrypted bytes out, for its caller while it goes up.
    pub(crate) fn relay_progress(&mut self, name: &str, sent: u64, total: u64) {
        let Some(w) = self
            .relays
            .get(name)
            .filter(|w| w.phase == Phase::Uploading)
        else {
            return;
        };
        if let Some(tx) = &w.progress {
            let _ = tx.send((sent, total)); // the caller gave up
        }
    }

    /// A kept upload's share sent to the host (`Sending { percent }`) as bytes of the file.
    pub(crate) fn send_progress(&mut self, friend: i64, caption: &str, percent: u8, size: u64) {
        let Some(id) = parse_caption(caption) else {
            return;
        };
        let Some(u) = self.uploads.get(&id).filter(|u| u.friend == friend) else {
            return;
        };
        if let Some(tx) = &u.progress {
            let _ = tx.send((received(size, percent), size)); // the caller gave up
        }
    }
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "progress_tests.rs"]
mod driven;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_the_share_of_the_attachments_size() {
        assert_eq!(received(1_000, 0), 0);
        assert_eq!(received(1_000, 37), 370);
        assert_eq!(received(1_000, 100), 1_000);
        assert_eq!(received(1_000, 250), 1_000, "never more than the file");
        assert_eq!(received(3, 50), 1);
        assert_eq!(received(1 << 30, 99), (1u64 << 30) * 99 / 100);
    }
}
