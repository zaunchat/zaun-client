//! The channel this client views, per community (`signal.presence { viewing }`, §10.5): the
//! host pushes a channel's events in full only to connections viewing it (the others get
//! `channel.activity` digests, and mentions), forwards typing only to its viewers, and forgets
//! the viewing at every hello. So the driver keeps the wish and says it after every ready,
//! `null` when no channel is viewed. The session sends it, and reads the viewed channel from
//! its cursor when the host reported more.

use std::collections::{HashMap, HashSet};

use zaun_community_protocol::ids::{ChannelId, CommunityId};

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
    /// A reconnection without a view says nothing, so the host keeps pushing every
    /// channel in full (`ClientBuilder::all_channels`).
    pub(crate) all_channels: bool,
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

    /// A fresh connection to `community` is ready: its host knows no view, and until told
    /// pushes every channel's events in full, so say it again, `null` when none is viewed.
    pub(crate) fn reconnected(&mut self, community: CommunityId) {
        self.sent_ms.remove(&community);
        if self.all_channels && !self.wish.contains_key(&community) {
            self.due.remove(&community);
        } else {
            self.due.insert(community);
        }
    }

    /// The communities to tell at `now` and what: due ones, and views not said for
    /// [`REFRESH_MS`].
    pub(crate) fn to_send(&self, now: u64) -> Vec<(CommunityId, Option<ChannelId>)> {
        let stale = self.wish.keys().filter(|c| {
            self.sent_ms
                .get(c)
                .is_some_and(|t| now >= t.saturating_add(REFRESH_MS))
        });
        let mut out: Vec<CommunityId> = self.due.iter().chain(stale).copied().collect();
        out.sort_unstable();
        out.dedup();
        out.into_iter()
            .map(|c| (c, self.wish.get(&c).copied()))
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
            if link.session.set_viewing(view, now).is_ok() {
                self.viewing_out.sent(community, now);
            }
        }
    }
}
