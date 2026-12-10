//! Every tick: holds that passed are cleared (and the application told), waiting commands go
//! in order once allowed, those that waited too long are answered with their refusal, and the
//! outbox's held posts are tried again.

use zaun_community_protocol::ids::CommunityId;

use super::rate::MAX_WAIT_MS;
use super::rate_command::refusal;
use super::rate_wait::Going;
use super::run::Driver;
use crate::event::Event;
use crate::limits::queue::Verdict;
use crate::limits::spread::jittered;
use crate::outbox::OutboxState;

/// How often the request-channel map is swept of ids no connection waits for.
const SWEEP_MS: u64 = 60_000;

impl Driver {
    pub(crate) fn rate_tick(&mut self, now: u64) {
        let cleared = self.rate.holds.expire(now);
        if !cleared.is_empty() {
            self.rate_publish();
            for (hold, announced) in cleared {
                if announced {
                    self.emit(Event::RateLimitCleared(hold));
                }
            }
        }
        // Posts held back are tried again: those whose hold passed go, the rest stay held.
        let held = self.outbox_held();
        self.outbox_unhold(now);
        self.rate_overdue(now);
        self.rate_release(now);
        if held {
            self.outbox_flush();
        }
        self.rate_sweep(now);
    }

    /// Sends what may go now, user actions first.
    fn rate_release(&mut self, now: u64) {
        if self.rate.queue.is_empty() {
            return;
        }
        let mut queue = std::mem::take(&mut self.rate.queue);
        let going = queue.take(now, |lane, w| {
            let g = Going::new(w.community, w.item.channel, w.item.kind, lane);
            match self.rate_wait(&g, now) {
                None => {
                    // Charged here, so the next one in this pass sees it.
                    if let Some(p) = self.rate.pacers.get_mut(&w.community) {
                        p.take(g.cost(), now);
                    }
                    Verdict::Go
                }
                Some(_) => Verdict::Wait,
            }
        });
        self.rate.queue = queue;
        for w in going {
            // Charged by the judge already.
            self.command_send(w.community, w.item, now, false);
        }
    }

    /// Answers what waited past [`MAX_WAIT_MS`] with the refusal of what still holds it.
    fn rate_overdue(&mut self, now: u64) {
        for w in self.rate.queue.overdue(now.saturating_sub(MAX_WAIT_MS)) {
            let lane = crate::limits::kind::lane(w.item.kind);
            let g = Going::new(w.community, w.item.channel, w.item.kind, lane);
            let answer = match self.rate_wait(&g, now) {
                Some(h) => Ok(refusal(w.item.kind, &h, now)),
                None => Err(crate::error::Error::Timeout(w.item.kind)),
            };
            let _ = w.item.reply.send(answer);
        }
    }

    /// Drops the request channels no connection waits for (their connection closed).
    fn rate_sweep(&mut self, now: u64) {
        if now < self.rate.swept.saturating_add(SWEEP_MS) {
            return;
        }
        self.rate.swept = now;
        let links = &self.links;
        self.rate
            .channels
            .retain(|id, _| links.values().any(|l| l.waiters.contains_key(id)));
    }

    /// Whether a post of the outbox is held back by a hold.
    fn outbox_held(&self) -> bool {
        self.outbox
            .items
            .iter()
            .any(|i| matches!(&i.entry.state, OutboxState::Sending { hold: Some(_), .. }))
    }

    /// A reconnect (`community`, or every one with `None`): what waits for it is spread
    /// again, user actions first.
    pub(crate) fn rate_reconnected(&mut self, community: Option<CommunityId>, now: u64) {
        let communities: Vec<_> = match community {
            Some(c) => vec![c],
            None => self.links.values().filter_map(|l| l.community).collect(),
        };
        for c in communities {
            self.rate.queue.defer(c, |lane| jittered(now, lane));
        }
    }
}
