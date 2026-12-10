//! A command from the application: sent at once unless a hold, slowmode or the pacer would
//! have the host refuse it, or one of its group already waits; then it waits in the client and
//! goes, in order, once allowed. One that would wait longer than [`MAX_WAIT_MS`] is answered
//! at once with the hold's refusal, for the application to show.

use crossbeam_channel::Sender;
use zaun_community_protocol::client::Response;
use zaun_community_protocol::envelope::{ErrorBody, ReasonField};
use zaun_community_protocol::ids::{ChannelId, CommunityId, RequestId};

use super::rate::{Held, MAX_WAIT_MS};
use super::rate_wait::Going;
use super::run::Driver;
use super::state::{SendFn, Waiter};
use crate::error::{Error, Result};
use crate::limits::kind::{lane, slowed};
use crate::limits::queue::Waiting;
use crate::limits::spread::jittered;
use crate::rate::{RateHold, RateReason};

impl Driver {
    /// `Request::Command`: `kind` in `community` (envelope channel `channel`).
    pub(crate) fn command(
        &mut self,
        community: CommunityId,
        kind: &'static str,
        channel: Option<ChannelId>,
        send: SendFn,
        reply: Sender<Result<Response>>,
    ) {
        let now = self.now();
        if !self.links.values().any(|l| l.community == Some(community)) {
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        }
        let g = Going::new(community, channel, kind, lane(kind));
        let mut waiting = Waiting {
            community,
            category: g.target.category,
            channel,
            new_message: slowed(kind),
            not_before: now,
            queued: now,
            item: Held {
                kind,
                channel,
                send,
                reply,
            },
        };
        let behind = self.rate.queue.waits(g.lane, &waiting);
        match self.rate_wait(&g, now) {
            None if !behind => return self.command_send(community, waiting.item, now, true),
            None => {}
            Some(h) if h.until > now.saturating_add(MAX_WAIT_MS) => {
                let _ = waiting.item.reply.send(Ok(refusal(kind, &h, now)));
                return;
            }
            Some(h) => waiting.not_before = jittered(h.until, g.lane),
        }
        self.rate.queue.push(g.lane, waiting);
    }

    /// Sends `held` on `community`'s session now, charging the pacer when `charge`.
    pub(crate) fn command_send(
        &mut self,
        community: CommunityId,
        held: Held,
        now: u64,
        charge: bool,
    ) {
        let Held {
            kind,
            channel,
            send,
            reply,
        } = held;
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(community))
        else {
            let _ = reply.send(Err(Error::UnknownCommunity));
            return;
        };
        match send(&mut link.session, now) {
            Ok(id) => {
                link.waiters.insert(id, Waiter::User(reply));
                if let Some(c) = channel {
                    self.rate.channels.insert(id, c);
                }
                let cost = Going::new(community, channel, kind, lane(kind)).cost();
                if charge && let Some(p) = self.rate.pacers.get_mut(&community) {
                    p.take(cost, now);
                }
            }
            Err(e) => {
                let _ = reply.send(Err(Error::Protocol(e.to_string())));
            }
        }
    }
}

/// The answer a command held longer than its caller waits gets: the refusal the host would
/// give, with the time left, so the application can show it.
pub(crate) fn refusal(kind: &'static str, h: &RateHold, now: u64) -> Response {
    let left = h.until.saturating_sub(now);
    let mut body = match h.reason {
        Some(RateReason::Slowmode) => ErrorBody::slowmode_active(left),
        Some(RateReason::Duplicate | RateReason::Cooldown | RateReason::Overload) | None => {
            ErrorBody::rate_limited(left, h.scope, h.category)
        }
    };
    if let Some(r) = h.reason.filter(|r| *r != RateReason::Slowmode) {
        let text = serde_json::to_value(r)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        body.extras.reason = Some(ReasonField::Text(text));
    }
    Response {
        request_id: RequestId::from_bytes([0; 16]),
        kind,
        result: Err(body),
    }
}
