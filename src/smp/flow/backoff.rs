//! Reconnect delay: 2 s growing by half each failure to 180 s, reset by a session that came up (Env/SQLite.hs `reconnectInterval`); each wait is spread at random over its upper half, so the clients of a relay that comes back do not all dial it at the same moment.
use std::time::Duration;

pub struct Backoff {
    min: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    #[must_use]
    pub fn new(min: Duration, max: Duration) -> Self {
        Self {
            min,
            max,
            next: min,
        }
    }

    /// The wait before the next attempt; the following one is half as long again.
    pub fn next_delay(&mut self) -> Duration {
        let now = self.next;
        self.next = (self.next + self.next / 2).min(self.max);
        now
    }

    pub fn reset(&mut self) {
        self.next = self.min;
    }
}

/// `d` spread at random over `[d/2, d]`.
#[cfg(feature = "native")]
#[must_use]
pub fn spread(d: Duration) -> Duration {
    let half = d / 2;
    let span = u64::try_from(half.as_millis()).unwrap_or(u64::MAX);
    let roll = crate::crypto::random_array::<8>()
        .map(u64::from_le_bytes)
        .unwrap_or(span / 2);
    half + Duration::from_millis(roll.checked_rem(span.saturating_add(1)).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "native")]
    #[test]
    fn a_wait_is_spread_over_its_upper_half() {
        let d = Duration::from_secs(10);
        let waits: std::collections::BTreeSet<_> = (0..100).map(|_| spread(d)).collect();
        assert!(waits.iter().all(|w| *w >= d / 2 && *w <= d), "{waits:?}");
        assert!(waits.len() > 10, "not spread: {waits:?}");
        assert_eq!(spread(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn backoff_grows_by_half_up_to_its_cap_and_resets() {
        let mut b = Backoff::new(Duration::from_secs(2), Duration::from_secs(5));
        let secs: Vec<_> = (0..4).map(|_| b.next_delay().as_millis()).collect();
        assert_eq!(secs, [2000, 3000, 4500, 5000]);
        b.reset();
        assert_eq!(b.next_delay(), Duration::from_secs(2));
    }
}
