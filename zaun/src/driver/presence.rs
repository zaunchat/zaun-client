//! Presence out (`signal.presence`, specification §10.5) and the `presence.list` asked for
//! once a community is ready. The host takes one presence per member per 3 s and drops the
//! rest, so the driver keeps the latest wish per connection and sends it when allowed, and
//! sends it again after every welcome: a `session.hello` clears the member's status, which
//! shows offline until it is set again.

use std::collections::{HashMap, HashSet};

use zaun_community_protocol::client::Response;
use zaun_community_protocol::command::object::Activity;
use zaun_community_protocol::command::signal::{Presence, PresenceStatus};
use zaun_community_protocol::ids::MemberId;

use super::run::Driver;
use super::state::Waiter;
use crate::event::Event;
use crate::lazy;

/// The host's presence window (§10.5).
const WINDOW_MS: u64 = 3_000;

/// The presence this client wants shown, and where it still has to go.
#[derive(Debug, Default)]
pub(crate) struct PresenceOut {
    pub(super) wish: Option<(PresenceStatus, Option<Activity>)>,
    /// Connections that have not been told the wish since their last welcome. Eviction: a
    /// connection leaves once told, or when it is gone.
    pub(super) due: HashSet<i64>,
    /// When each connection was last told. Eviction: when the connection is gone.
    pub(super) sent_ms: HashMap<i64, u64>,
}

impl PresenceOut {
    /// `friend`'s session was welcomed: the host cleared the status, so the wish is due again.
    /// The host's window is the member's and outlives the hello, so it still waits for it.
    pub(crate) fn welcomed(&mut self, friend: i64) {
        if self.wish.is_some() {
            self.due.insert(friend);
        }
    }

    /// Whether `friend` may be told at `now`: due, and outside the host's window.
    pub(crate) fn may_send(&self, friend: i64, now: u64) -> bool {
        self.due.contains(&friend)
            && self
                .sent_ms
                .get(&friend)
                .is_none_or(|t| now >= t.saturating_add(WINDOW_MS))
    }
}

impl Driver {
    /// Sets the presence for every community, now or as soon as each window allows.
    pub(crate) fn set_presence(&mut self, status: PresenceStatus, activity: Option<Activity>) {
        self.presence_out.wish = Some((status, activity));
        self.presence_out.due = self.links.keys().copied().collect();
        let now = self.now();
        self.flush_presence(now);
    }

    /// Sends the wished presence on each connection that is due and allowed.
    pub(crate) fn flush_presence(&mut self, now: u64) {
        let Some((status, activity)) = self.presence_out.wish.clone() else {
            return;
        };
        let due: Vec<i64> = self.presence_out.due.iter().copied().collect();
        for friend in due {
            let open = self.presence_out.may_send(friend, now);
            let Some(link) = self.links.get_mut(&friend) else {
                self.presence_out.due.remove(&friend);
                self.presence_out.sent_ms.remove(&friend);
                continue;
            };
            let Some(community) = link.community.filter(|_| open) else {
                continue;
            };
            let body = Presence {
                status: Some(status),
                activity: activity.clone(),
                ..Presence::default()
            };
            if link
                .session
                .send_signal(&body, Some(community), None)
                .is_ok()
            {
                self.presence_out.sent_ms.insert(friend, now);
                self.presence_out.due.remove(&friend);
            }
        }
    }

    /// A community became ready: ask who is online, a page at a time with the members listed
    /// when the host has `members.lazy` (the whole list in one answer otherwise). The wish
    /// went (or waits) since the welcome.
    pub(crate) fn request_presences(&mut self, friend: i64) {
        self.ask_presences(friend, None);
        let now = self.now();
        self.flush_presence(now);
    }

    fn ask_presences(&mut self, friend: i64, after: Option<MemberId>) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        let lazy = self
            .cache
            .lock()
            .ok()
            .and_then(|c| c.get(&community).map(|d| d.supports(lazy::CAPABILITY)))
            .unwrap_or(false);
        let body = lazy::PresencePage::of(after, lazy);
        if let Ok(id) = link.session.send(&body, Some(community), None, now) {
            link.waiters.insert(id, Waiter::Presences(after.is_none()));
        }
    }

    /// A `presence.list` page: the first replaces the community's presences, later ones add
    /// to them; the members it carries go into the cache. Asks for the next page, if any.
    pub(crate) fn presences_page(&mut self, friend: i64, first: bool, r: &Response) {
        let Some(community) = self.links.get(&friend).and_then(|l| l.community) else {
            return;
        };
        let Ok(page) = r.decode::<lazy::PresencePage>() else {
            return;
        };
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            if first {
                c.set_presences(Vec::new());
            }
            c.add_presences(page.presences);
            for m in page.members {
                c.members.insert(m.member_id, m);
            }
            if page.count.is_some() {
                c.online_count = page.count;
            }
            if page.member_count.is_some() {
                c.member_count = page.member_count;
            }
        }
        if let Some(next) = page.next {
            self.ask_presences(friend, Some(next));
        }
        self.emit(Event::Presences(community));
    }
}
