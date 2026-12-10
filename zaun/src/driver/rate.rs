//! The driver's rate limiting: the holds in force, each community's pacer, the commands that
//! wait for them, and the holds as the client handle reads them (`rate_limits`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use crossbeam_channel::Sender;
use zaun_community_protocol::client::Response;
use zaun_community_protocol::ids::{ChannelId, CommunityId, RequestId};

use super::run::Driver;
use super::state::SendFn;
use crate::error::Result;
use crate::limits::holds::Holds;
use crate::limits::pacer::Pacer;
use crate::limits::queue::Queue;
use crate::rate::RateHold;

/// The holds as the client handle reads them.
pub(crate) type View = Arc<Mutex<Vec<RateHold>>>;

/// The longest a command waits in the client: one held longer is answered at once with the
/// hold's refusal (the caller's own timeout is longer), so nothing goes after its caller gave
/// up. Outbox posts have no caller to time out and always wait.
pub(crate) const MAX_WAIT_MS: u64 = 30_000;

/// The most last-post times kept for slowmode; past it the oldest go (a post that old is past
/// any slowmode, at most six hours).
const LAST_POSTS: usize = 1_024;

/// A command waiting in the client.
pub(crate) struct Held {
    pub(crate) kind: &'static str,
    pub(crate) channel: Option<ChannelId>,
    pub(crate) send: SendFn,
    pub(crate) reply: Sender<Result<Response>>,
}

/// Everything rate limiting keeps.
#[derive(Default)]
pub(crate) struct Rate {
    pub(crate) holds: Holds,
    /// Each community's budgets, from its last welcome. Eviction: with the community.
    pub(crate) pacers: HashMap<CommunityId, Pacer>,
    pub(crate) queue: Queue<Held>,
    /// The channel of each request sent with one, for a refusal's channel scope and slowmode.
    /// Eviction: on its answer or give-up, and the sweep drops ids no connection waits for.
    pub(crate) channels: HashMap<RequestId, ChannelId>,
    /// When this member's last post in a channel was accepted, for slowmode. Eviction: the
    /// oldest past [`LAST_POSTS`], and a community's with it.
    pub(crate) last_post: HashMap<(CommunityId, ChannelId), u64>,
    pub(crate) view: View,
    /// When the last sweep ran.
    pub(crate) swept: u64,
}

impl Rate {
    pub(crate) fn new(view: View) -> Self {
        Self {
            view,
            ..Self::default()
        }
    }

    /// Notes a post accepted in `channel` at `now`.
    pub(crate) fn posted(&mut self, community: CommunityId, channel: ChannelId, now: u64) {
        if self.last_post.len() >= LAST_POSTS
            && let Some(oldest) = self
                .last_post
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| *k)
        {
            self.last_post.remove(&oldest);
        }
        self.last_post.insert((community, channel), now);
    }
}

impl Driver {
    /// Publishes the holds to the client handle.
    pub(crate) fn rate_publish(&self) {
        *self
            .rate
            .view
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = self.rate.holds.of(None);
    }

    /// `community` is forgotten here: its waiting commands are answered `Closed`, its holds,
    /// budgets and post times go.
    pub(crate) fn rate_forget(&mut self, community: CommunityId) {
        self.rate_closed(community);
        self.rate.holds.forget(community);
        self.rate.pacers.remove(&community);
        self.rate.last_post.retain(|(c, _), _| *c != community);
        self.rate_publish();
    }

    /// `community`'s connection closed: what waited for it cannot go.
    pub(crate) fn rate_closed(&mut self, community: CommunityId) {
        for w in self.rate.queue.drain_community(community) {
            let _ = w.item.reply.send(Err(crate::error::Error::Closed));
        }
    }
}
