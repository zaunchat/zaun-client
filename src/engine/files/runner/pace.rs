//! How fast the runner opens tunnels: the tunnel lets one address start 30 a minute and refuses the rest, so files keep under it with room for the relays, and under what it took when it refused one anyway (other tabs and devices share the address).
use std::collections::VecDeque;

/// New tunnels for files in any minute, at most.
const PER_MINUTE: usize = 26;
const MINUTE: u64 = 60_000;

#[derive(Default)]
pub(super) struct Pace {
    /// When each tunnel of the last minute was dialled. Eviction: a minute after; bounded by
    /// `PER_MINUTE`.
    dials: VecDeque<u64>,
    /// A dial waits for the window to move.
    held: bool,
    /// What the tunnel took in the minute before it refused, and until when that stands in
    /// for `PER_MINUTE`.
    cap: (usize, u64),
}

impl Pace {
    /// Whether a tunnel may be dialled now; if so it counts.
    pub(super) fn allow(&mut self, now: u64) -> bool {
        while self.dials.front().is_some_and(|t| t + MINUTE <= now) {
            self.dials.pop_front();
        }
        let (cap, until) = self.cap;
        let limit = if now < until { cap } else { PER_MINUTE };
        self.held = self.dials.len() >= limit;
        if !self.held {
            self.dials.push_back(now);
        }
        !self.held
    }

    /// The tunnel refused a tunnel: for a minute, no more a minute than it took.
    pub(super) fn refused(&mut self, now: u64) {
        let took = self.dials.len().saturating_sub(1).max(1);
        self.cap = (took, now + MINUTE);
    }

    /// When a held dial may go, if one is held.
    pub(super) fn next_deadline(&self) -> Option<u64> {
        self.held
            .then(|| self.dials.front().map(|t| t + MINUTE))
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnels_past_the_limit_wait_for_the_oldest_to_leave_the_window() {
        let mut p = Pace::default();
        assert!((0..PER_MINUTE as u64).all(|i| p.allow(1_000 + i)));
        assert!(!p.allow(2_000));
        assert_eq!(p.next_deadline(), Some(61_000));
        assert!(!p.allow(60_999));
        assert!(p.allow(61_000));
        assert_eq!(p.next_deadline(), None);
    }

    #[test]
    fn after_a_refusal_no_more_a_minute_than_the_tunnel_took() {
        let mut p = Pace::default();
        assert!((0..6).all(|i| p.allow(1_000 + i)));
        p.refused(2_000);
        assert!(!p.allow(2_000), "the sixth was refused: five a minute");
        assert!(p.allow(61_005), "the window moved past them all");
        assert!(
            p.allow(62_001),
            "and a minute after the refusal, the full limit"
        );
    }
}
