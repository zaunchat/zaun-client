//! The holds in force: one per (community, scope, channel, category, slowmode or not), each
//! from a refusal's `retry_after_ms` or this client's own pacing, merged by key so a burst of
//! refusals is one hold that only grows.

use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::rate::{RateHold, RateReason};

/// A hold, and the end the application was last told of, if any (it hears the end of what it
/// heard the start of).
#[derive(Debug, Clone)]
struct Entry {
    hold: RateHold,
    told: Option<u64>,
}

/// What [`Holds::record`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// A new hold.
    New,
    /// An existing hold now ends later.
    Extended,
    /// An existing hold already ended as late.
    Same,
}

/// A command about to go: what a hold is matched against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Target<'a> {
    pub(crate) community: CommunityId,
    pub(crate) channel: Option<ChannelId>,
    pub(crate) kind: &'a str,
    pub(crate) category: Option<RateCategory>,
}

/// Every hold in force. Eviction: a hold leaves once its `until` passes ([`Holds::expire`]),
/// or with its community ([`Holds::forget`]). At most one per key, and keys are few (scopes ×
/// the ten budgets × the channels a member posts in at once), so a scan is cheap.
#[derive(Debug, Default)]
pub(crate) struct Holds {
    entries: Vec<Entry>,
}

fn same_key(a: &RateHold, b: &RateHold) -> bool {
    a.community == b.community
        && a.scope == b.scope
        && a.channel == b.channel
        && a.category == b.category
        && (a.reason == Some(RateReason::Slowmode)) == (b.reason == Some(RateReason::Slowmode))
}

/// Whether `hold` keeps `t` from being sent.
pub(crate) fn blocks(hold: &RateHold, t: &Target<'_>) -> bool {
    if hold.community != t.community {
        return false;
    }
    if hold.reason == Some(RateReason::Slowmode) {
        return crate::limits::kind::slowed(t.kind) && hold.channel == t.channel;
    }
    let place = match hold.scope {
        RateScope::Channel => hold.channel.is_none() || hold.channel == t.channel,
        RateScope::Connection
        | RateScope::Member
        | RateScope::Invite
        | RateScope::Community
        | RateScope::Host => true,
    };
    let budget = match hold.category {
        None | Some(RateCategory::Commands) => true,
        Some(c) => t.category == Some(c),
    };
    place && budget
}

impl Holds {
    /// Keeps `hold`, merged with the one of its key: the later end wins, and the newest
    /// refusal names the command.
    pub(crate) fn record(&mut self, hold: RateHold) -> Recorded {
        let Some(e) = self.entries.iter_mut().find(|e| same_key(&e.hold, &hold)) else {
            self.entries.push(Entry { hold, told: None });
            return Recorded::New;
        };
        if hold.until <= e.hold.until {
            return Recorded::Same;
        }
        e.hold = hold;
        Recorded::Extended
    }

    /// Marks the hold of `hold`'s key as told to the application, ending at `hold.until`.
    pub(crate) fn announce(&mut self, hold: &RateHold) {
        if let Some(e) = self.entries.iter_mut().find(|e| same_key(&e.hold, hold)) {
            e.told = Some(hold.until);
        }
    }

    /// The end the application was last told of for `hold`'s key, if it was told.
    pub(crate) fn told(&self, hold: &RateHold) -> Option<u64> {
        self.entries
            .iter()
            .find(|e| same_key(&e.hold, hold))
            .and_then(|e| e.told)
    }

    /// The hold that keeps `t` back longest at `now`, if any.
    pub(crate) fn blocking(&self, t: &Target<'_>, now: u64) -> Option<&RateHold> {
        self.entries
            .iter()
            .map(|e| &e.hold)
            .filter(|h| h.until > now && blocks(h, t))
            .max_by_key(|h| h.until)
    }

    /// Takes out the holds that passed at `now`; each comes with whether it was announced.
    pub(crate) fn expire(&mut self, now: u64) -> Vec<(RateHold, bool)> {
        if self.entries.iter().all(|e| e.hold.until > now) {
            return Vec::new();
        }
        let (gone, kept) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.hold.until <= now);
        self.entries = kept;
        gone.into_iter()
            .map(|e: Entry| (e.hold, e.told.is_some()))
            .collect()
    }

    /// The holds of `community` (every one with `None`).
    pub(crate) fn of(&self, community: Option<CommunityId>) -> Vec<RateHold> {
        self.entries
            .iter()
            .filter(|e| community.is_none_or(|c| e.hold.community == c))
            .map(|e| e.hold.clone())
            .collect()
    }

    /// Drops every hold of `community` (it is forgotten here).
    pub(crate) fn forget(&mut self, community: CommunityId) {
        self.entries.retain(|e| e.hold.community != community);
    }
}
