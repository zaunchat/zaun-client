//! What the host says about rates: a `RATE_LIMITED` or `SLOWMODE_ACTIVE` refusal becomes a
//! hold (the session resends the refused request itself, with the same `request_id`, once it
//! passes); an accepted post starts the channel's slowmode; a welcome brings the budgets.

use zaun_community_protocol::client::Response;
use zaun_community_protocol::envelope::{ErrorBody, RateCategory, RateScope};
use zaun_community_protocol::error_code::ErrorCode;
use zaun_community_protocol::ids::RequestId;

use super::rate_wait::Going;
use super::run::Driver;
use crate::limits::kind::lane;
use crate::rate::{RateHold, RateReason};

impl Driver {
    /// Request `id` (`kind`) on connection `friend` was refused for now, to be resent at
    /// `retry_at`; `pending` is its outbox post, if it is one.
    pub(crate) fn rate_refused(
        &mut self,
        friend: i64,
        id: &RequestId,
        kind: &'static str,
        error: &ErrorBody,
        retry_at: u64,
        pending: Option<u64>,
    ) {
        let slowmode = match error.code {
            ErrorCode::SlowmodeActive => true,
            ErrorCode::RateLimited => false,
            _ => return,
        };
        let now = self.now();
        let Some(community) = self.links.get(&friend).and_then(|l| l.community) else {
            return;
        };
        let channel = self.rate.channels.get(id).copied().or_else(|| {
            let p = pending?;
            self.outbox
                .items
                .iter()
                .find(|i| i.entry.pending == p)
                .map(|i| i.entry.channel)
        });
        let scope = match (slowmode, error.extras.scope) {
            (true, _) => RateScope::Channel,
            (false, s) => s.unwrap_or(RateScope::Member),
        };
        let reason = if slowmode {
            Some(RateReason::Slowmode)
        } else {
            let text = error.extras.reason.as_ref().map(|r| r.as_str());
            text.and_then(RateReason::parse)
                .filter(|r| *r != RateReason::Slowmode)
        };
        let wait = error.extras.retry_after_ms.unwrap_or(0);
        let hold = RateHold {
            community,
            // Only a channel's own budget is kept per channel.
            channel: channel.filter(|_| scope == RateScope::Channel),
            scope,
            category: if slowmode {
                Some(RateCategory::Messages)
            } else {
                error.extras.category
            },
            reason,
            until: retry_at.max(now.saturating_add(wait)),
            command: kind.to_owned(),
            pending,
        };
        // A host that advertises no budget is learned from: what follows is spaced out.
        // Only from an ordinary budget: a duplicate or a cooldown says nothing of the pace.
        let ordinary = !slowmode && reason.is_none();
        if ordinary && matches!(scope, RateScope::Member | RateScope::Connection) {
            let c = hold.category.unwrap_or(RateCategory::Commands);
            self.rate
                .pacers
                .entry(community)
                .or_default()
                .learn(c, wait, now);
        }
        let mut g = Going::new(community, channel, kind, lane(kind));
        g.pending = pending;
        let hold = self.rate_note(hold, &g);
        if let Some(p) = pending {
            self.outbox_hold(p, Some(hold));
        }
    }

    /// The host answered request `r` on connection `friend`: its channel is no longer kept,
    /// and an accepted post starts that channel's slowmode.
    pub(crate) fn rate_answered(&mut self, friend: i64, r: &Response) {
        let Some(channel) = self.rate.channels.remove(&r.request_id) else {
            return;
        };
        let Some(community) = self.links.get(&friend).and_then(|l| l.community) else {
            return;
        };
        if r.result.is_ok() && crate::limits::kind::slowed(r.kind) {
            let now = self.now();
            self.rate.posted(community, channel, now);
        }
    }

    /// Request `id` was given up: its channel is no longer kept.
    pub(crate) fn rate_gave_up(&mut self, id: &RequestId) {
        self.rate.channels.remove(id);
    }

    /// `friend`'s session was welcomed: its community's budgets are the welcome's, and what
    /// waited for it is spread again.
    pub(crate) fn rate_welcomed(&mut self, friend: i64) {
        let now = self.now();
        let Some(link) = self.links.get(&friend) else {
            return;
        };
        let (Some(community), Some(welcome)) = (link.community, link.session.welcome()) else {
            return;
        };
        self.rate
            .pacers
            .entry(community)
            .or_default()
            .configure(&welcome.limits);
        self.rate_reconnected(Some(community), now);
    }
}
