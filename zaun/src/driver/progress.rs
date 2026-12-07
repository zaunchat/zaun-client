//! Download progress: a received file's `Receiving { percent }` as bytes of the attachment, reported once per change.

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
}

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
