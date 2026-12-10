//! When waiting commands go once nothing holds them: spread at random, user actions within a
//! moment and background reading after them, so a hold's end or a reconnect is not a burst
//! that the host refuses again (and every client of a host that comes back does not resend at
//! the same instant).

use super::kind::Lane;

/// User actions go within this many ms of `base`.
pub(crate) const USER_SPREAD_MS: u64 = 250;
/// Background reading starts this many ms after `base`, behind the user actions…
pub(crate) const BACKGROUND_AFTER_MS: u64 = 500;
/// …and spreads over this many ms more.
pub(crate) const BACKGROUND_SPREAD_MS: u64 = 2_500;

/// When a command of `lane` goes after `base`; `draw(max)` is a random number in `0..max`.
pub(crate) fn release_at(base: u64, lane: Lane, draw: impl FnOnce(u64) -> u64) -> u64 {
    match lane {
        Lane::User => base.saturating_add(draw(USER_SPREAD_MS).min(USER_SPREAD_MS)),
        Lane::Background => base
            .saturating_add(BACKGROUND_AFTER_MS)
            .saturating_add(draw(BACKGROUND_SPREAD_MS).min(BACKGROUND_SPREAD_MS)),
    }
}

/// [`release_at`] with the protocol's random draw.
pub(crate) fn jittered(base: u64, lane: Lane) -> u64 {
    release_at(base, lane, zaun_community_protocol::client::jitter)
}
