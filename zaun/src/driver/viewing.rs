//! The channel this client views, per community (`signal.presence { viewing }`, §10.5): the
//! host forwards typing only to active members viewing that channel, and forgets the viewing
//! with the connection, so the driver keeps the wish and says it again after every ready.

use std::collections::{HashMap, HashSet};

use zaun_community_protocol::command::signal::Presence;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::json::Patch;

use super::run::Driver;

/// Said again this often while it holds: the host counts a member as active (and pushes it
/// typing) only within 5 minutes of its last command or ack (§10.5).
pub(crate) const REFRESH_MS: u64 = 4 * 60_000;

/// The channel viewed in each community, and the communities still to be told.
#[derive(Debug, Default)]
pub(crate) struct ViewingOut {
    /// Eviction: an entry leaves when the view is cleared or its community leaves the cache.
    wish: HashMap<CommunityId, ChannelId>,
    /// Communities whose host has not heard the wish (or the clearing) yet.
    due: HashSet<CommunityId>,
    /// When each community was last told. Eviction: as `wish`, and on clearing.
    sent_ms: HashMap<CommunityId, u64>,
}

impl ViewingOut {
    /// Records the view in `community` (`None`: no channel); it is due at once.
    pub(crate) fn set(&mut self, community: CommunityId, channel: Option<ChannelId>) {
        match channel {
            Some(ch) => self.wish.insert(community, ch),
            None => self.wish.remove(&community),
        };
        self.due.insert(community);
    }

    /// A fresh connection to `community` is ready: its host knows no view, so say it again
    /// (a cleared view needs nothing, the host has none).
    pub(crate) fn reconnected(&mut self, community: CommunityId) {
        self.sent_ms.remove(&community);
        if self.wish.contains_key(&community) {
            self.due.insert(community);
        } else {
            self.due.remove(&community);
        }
    }

    /// The communities to tell at `now` and what: due ones, and views not said for
    /// [`REFRESH_MS`].
    pub(crate) fn to_send(&self, now: u64) -> Vec<(CommunityId, Patch<ChannelId>)> {
        let stale = self.wish.keys().filter(|c| {
            self.sent_ms
                .get(c)
                .is_some_and(|t| now >= t.saturating_add(REFRESH_MS))
        });
        let mut out: Vec<CommunityId> = self.due.iter().chain(stale).copied().collect();
        out.sort_unstable();
        out.dedup();
        out.into_iter()
            .map(|c| {
                let view = self.wish.get(&c).map_or(Patch::Clear, |ch| Patch::Set(*ch));
                (c, view)
            })
            .collect()
    }

    /// `community`'s host heard the view at `now`.
    pub(crate) fn sent(&mut self, community: CommunityId, now: u64) {
        self.due.remove(&community);
        if self.wish.contains_key(&community) {
            self.sent_ms.insert(community, now);
        } else {
            self.sent_ms.remove(&community);
        }
    }

    /// `community` is gone: nothing more to say there.
    pub(crate) fn forget(&mut self, community: CommunityId) {
        self.wish.remove(&community);
        self.due.remove(&community);
        self.sent_ms.remove(&community);
    }
}

/// The `signal.presence` body that says only the view: `{"viewing": id}` or `{"viewing": null}`.
pub(crate) fn viewing_body(view: Patch<ChannelId>) -> Presence {
    Presence {
        viewing: view,
        ..Presence::default()
    }
}

impl Driver {
    /// Records the channel viewed in `community` (`None`: none) and tells its host now if it
    /// can, or once the community is ready.
    pub(crate) fn set_viewing(&mut self, community: CommunityId, channel: Option<ChannelId>) {
        self.viewing_out.set(community, channel);
        let now = self.now();
        self.flush_viewing(now);
    }

    /// Sends each due view on its community's connection. Not under the 3 s presence window:
    /// the host throttles only `status`, so a channel switch goes at once.
    pub(crate) fn flush_viewing(&mut self, now: u64) {
        for (community, view) in self.viewing_out.to_send(now) {
            let known = self
                .cache
                .lock()
                .ok()
                .is_some_and(|cache| cache.contains_key(&community));
            if !known {
                self.viewing_out.forget(community);
                continue;
            }
            let Some(link) = self
                .links
                .values_mut()
                .find(|l| l.community == Some(community))
            else {
                continue;
            };
            // Not ready yet (`NotReady`): stays due, and `reconnected` says it again anyway.
            if link
                .session
                .send_signal(&viewing_body(view), Some(community), None)
                .is_ok()
            {
                self.viewing_out.sent(community, now);
            }
        }
    }
}
