//! Whether a command may go now: a hold in force, the channel's slowmode or this client's
//! pacing may keep it back; a user action kept back becomes a hold the application hears of.

use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::run::Driver;
use crate::event::Event;
use crate::limits::holds::{Recorded, Target};
use crate::limits::kind::{Lane, category};
use crate::limits::pacer::Cost;
use crate::rate::RateHold;

/// What a command about to go is, for the holds and the pacer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Going<'a> {
    pub(crate) target: Target<'a>,
    pub(crate) lane: Lane,
    pub(crate) mentions: u64,
    pub(crate) pending: Option<u64>,
}

impl<'a> Going<'a> {
    pub(crate) fn new(
        community: CommunityId,
        channel: Option<ChannelId>,
        kind: &'a str,
        lane: Lane,
    ) -> Self {
        let target = Target {
            community,
            channel,
            kind,
            category: category(kind),
        };
        Self {
            target,
            lane,
            mentions: 0,
            pending: None,
        }
    }

    pub(crate) fn cost(&self) -> Cost {
        Cost {
            category: self.target.category,
            mentions: self.mentions,
            lane: self.lane,
        }
    }
}

/// How much later a told hold must end before the application is told again.
const RETELL_MS: u64 = 1_000;

impl Driver {
    /// The hold `g` waits for at `now`, if any: a hold in force, the channel's slowmode, or
    /// this client's own pacing (which becomes a hold the application hears of).
    pub(crate) fn rate_wait(&mut self, g: &Going<'_>, now: u64) -> Option<RateHold> {
        if let Some(h) = self.rate.holds.blocking(&g.target, now) {
            let h = h.clone();
            return Some(self.rate_note(h, g));
        }
        if let Some(h) = self.slowmode_hold(g, now) {
            return Some(self.rate_note(h, g));
        }
        let t = g.target;
        let ready = self
            .rate
            .pacers
            .get(&t.community)
            .map_or(now, |p| p.ready_at(g.cost(), now));
        if ready <= now {
            return None;
        }
        let hold = RateHold {
            community: t.community,
            channel: None,
            scope: RateScope::Member,
            category: t.category.or(Some(RateCategory::Commands)),
            reason: None,
            until: ready,
            command: t.kind.to_owned(),
            pending: g.pending,
        };
        // Background reading waiting for its share is no hold on anything else.
        match g.lane {
            Lane::User => Some(self.rate_note(hold, g)),
            Lane::Background => Some(hold),
        }
    }

    /// Keeps `hold`, and tells the application when it holds a user action it was not told
    /// of yet (or now ends later). Returns the hold as kept.
    pub(crate) fn rate_note(&mut self, mut hold: RateHold, g: &Going<'_>) -> RateHold {
        if g.lane == Lane::User {
            g.target.kind.clone_into(&mut hold.command);
            hold.pending = g.pending;
        }
        let fresh = !matches!(self.rate.holds.record(hold.clone()), Recorded::Same);
        // Told again only when it ends noticeably later (pacing moves the end a little with
        // every command it lets go).
        let told = self.rate.holds.told(&hold);
        if g.lane == Lane::User && told.is_none_or(|t| hold.until > t.saturating_add(RETELL_MS)) {
            self.rate.holds.announce(&hold);
            self.emit(Event::RateLimited(hold.clone()));
        }
        if fresh {
            self.rate_publish();
        }
        hold
    }
}
