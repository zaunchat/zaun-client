//! How often a transfer tells its progress: a message's file in 5% steps (Subscriber.hs `SFPROG`), a file put up once in 1% steps of its bytes, each with its end.
use crossbeam_channel::Sender;

use super::transfers::{FileDone, FileKey};
use crate::engine::jobs::JobDone;

/// A message's file is told this many percent further each time: each step is saved and shown.
const STEP: u8 = 5;
/// A file put up once is told each time this many hundredths of it more went out.
const FINE_STEPS: u64 = 100;

fn percent(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    u8::try_from(done.min(total) * 100 / total).unwrap_or(100)
}

/// Posts progress when it moved a step further than the last one posted, and the end.
pub(super) struct Throttle {
    key: FileKey,
    job: u64,
    last: u8,
    /// The bytes last told of a file put up once; `None` before the first, which is told.
    told: Option<u64>,
}

impl Throttle {
    pub(super) fn new(key: FileKey, job: u64) -> Self {
        Self {
            key,
            job,
            last: 0,
            told: None,
        }
    }

    pub(super) fn tell(&mut self, done: u64, total: u64, tx: &Sender<JobDone>) {
        let (key, job) = (self.key, self.job);
        if key.is_shared() {
            let sent = done.min(total);
            if !self.due(sent, total) {
                return;
            }
            self.told = Some(sent);
            let progress = FileDone::UploadProgress {
                key,
                job,
                sent,
                total,
            };
            let _ = tx.send(JobDone::File(progress)); // the engine is gone
            return;
        }
        let p = percent(done, total);
        if p >= self.last.saturating_add(STEP) || (p == 100 && self.last < 100) {
            self.last = p;
            let progress = FileDone::Progress {
                key,
                job,
                percent: p,
            };
            let _ = tx.send(JobDone::File(progress)); // the engine is gone
        }
    }

    /// The first bytes, each 1% further, and the end; never fewer than told, which a
    /// chunk sent again would give.
    fn due(&self, sent: u64, total: u64) -> bool {
        let Some(last) = self.told else {
            return true;
        };
        let step = (total / FINE_STEPS).max(1);
        sent > last && (sent == total || sent - last >= step)
    }
}

#[cfg(test)]
mod tests {
    use crossbeam_channel::unbounded;

    use super::*;

    fn told(key: FileKey, moves: impl IntoIterator<Item = u64>, total: u64) -> Vec<JobDone> {
        let (tx, rx) = unbounded();
        let mut progress = Throttle::new(key, 1);
        for done in moves {
            progress.tell(done, total, &tx);
        }
        rx.try_iter().collect()
    }

    fn percents(seen: Vec<JobDone>) -> Vec<u8> {
        (seen.into_iter())
            .filter_map(|j| match j {
                JobDone::File(FileDone::Progress { percent, .. }) => Some(percent),
                JobDone::File(_) | JobDone::Relay(_) => None,
            })
            .collect()
    }

    fn bytes(seen: Vec<JobDone>) -> Vec<(u64, u64)> {
        (seen.into_iter())
            .filter_map(|j| match j {
                JobDone::File(FileDone::UploadProgress { sent, total, .. }) => Some((sent, total)),
                JobDone::File(_) | JobDone::Relay(_) => None,
            })
            .collect()
    }

    const MESSAGE: FileKey = FileKey { friend: 1, item: 2 };

    #[test]
    fn progress_is_posted_in_steps_of_five_percent() {
        let seen = percents(told(MESSAGE, 0..=100, 100));
        assert_eq!(seen, (1..=20).map(|n| n * 5).collect::<Vec<u8>>());
    }

    #[test]
    fn the_end_is_posted_even_off_a_five_percent_step() {
        assert_eq!(
            told(MESSAGE, [96, 100, 100], 100).len(),
            2,
            "96, then 100 once"
        );
    }

    #[test]
    fn a_file_put_up_once_is_told_in_bytes_from_the_first_value_in_one_percent_steps() {
        let total = 1_000_000;
        let seen = bytes(told(FileKey::shared(3), (0..=total).step_by(1_000), total));
        assert_eq!(
            seen.first(),
            Some(&(0, total)),
            "the start, before any byte"
        );
        assert_eq!(seen.last(), Some(&(total, total)), "the end");
        assert_eq!(seen.len(), 101, "0, then every 1%");
        assert!(seen.windows(2).all(|w| w[1].0 - w[0].0 >= total / 100));
    }

    #[test]
    fn a_file_put_up_once_never_goes_back_and_tells_its_end_once() {
        let total = 100_000;
        let moves = [0, 50_000, 20_000, 50_500, 60_000, 99_999, total, total];
        let seen = bytes(told(FileKey::shared(3), moves, total));
        assert_eq!(
            seen,
            [
                (0, total),
                (50_000, total),
                (60_000, total),
                (99_999, total),
                (total, total)
            ],
            "a retried chunk is not told again, nor less than 1% more"
        );
    }

    #[test]
    fn a_tiny_file_put_up_once_is_told_byte_by_byte_and_never_past_its_size() {
        let seen = bytes(told(FileKey::shared(3), [0, 1, 2, 9], 3));
        assert_eq!(seen, [(0, 3), (1, 3), (2, 3), (3, 3)]);
    }
}
