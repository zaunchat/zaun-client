//! Slowmode as this client keeps it: a new message in a channel with `slowmode_s` waits that
//! long after this member's last accepted post there, unless the member bypasses it
//! (`BYPASS_SLOWMODE`, or the owner), so the host never has to refuse it.

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::envelope::{RateCategory, RateScope};

use super::rate_wait::Going;
use super::run::Driver;
use crate::limits::kind::slowed;
use crate::rate::{RateHold, RateReason};

impl Driver {
    /// The slowmode hold `g` waits for at `now`, if any. A channel the cache does not know, or
    /// permissions it cannot work out, are not paced (the host still decides).
    pub(crate) fn slowmode_hold(&self, g: &Going<'_>, now: u64) -> Option<RateHold> {
        let t = g.target;
        let channel = t.channel?;
        if !slowed(t.kind) {
            return None;
        }
        let last = *self.rate.last_post.get(&(t.community, channel))?;
        let seconds = {
            let cache = self.cache.lock().ok()?;
            let data = cache.get(&t.community)?;
            let slowmode = data.channels.get(&channel)?.slowmode_s;
            let bypass = data.is_owner
                || data
                    .permissions(&data.me, Some(&channel), now)
                    .is_none_or(|r| r.has(Permissions::BYPASS_SLOWMODE));
            if bypass {
                return None;
            }
            slowmode
        };
        let until = last.saturating_add(u64::from(seconds).saturating_mul(1_000));
        (until > now).then(|| RateHold {
            community: t.community,
            channel: Some(channel),
            scope: RateScope::Channel,
            category: Some(RateCategory::Messages),
            reason: Some(RateReason::Slowmode),
            until,
            command: t.kind.to_owned(),
            pending: g.pending,
        })
    }
}
