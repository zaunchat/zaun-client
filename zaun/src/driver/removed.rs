//! The end of a membership on this device: after `community.leave` succeeds or the host says
//! `member.removed`, and before a join replaces what an earlier membership left behind.

use std::sync::PoisonError;

use zaun_community_protocol::event::RemovalReason;
use zaun_community_protocol::ids::CommunityId;

use super::connect::fail_waiters;
use super::run::Driver;
use crate::error::Error;
use crate::event::Event;

impl Driver {
    /// Forgets `community` (its connection, cache, saved state and keys, pins, voice and any
    /// move) and reports [`Event::Removed`]. The host gives the leaver no event, so a
    /// successful `community.leave` comes here as `Left`.
    pub(crate) fn removed(&mut self, community: CommunityId, reason: RemovalReason) {
        self.drop_membership(community, None);
        self.emit(Event::Removed { community, reason });
    }

    /// Before a join of `community` on connection `friend` writes its keys: what an earlier
    /// membership of it left here (a connection that never came back, its state and keys) is
    /// superseded by the host's acceptance, so it goes, with no event.
    pub(crate) fn supersede(&mut self, community: CommunityId, friend: i64) {
        self.drop_membership(community, Some(friend));
    }

    /// Why a join of `community` must not go ahead: it is connected in this run (a link the
    /// host has welcomed), so a live membership would be replaced, or this device holds its
    /// root key, which a join must never put at risk.
    pub(crate) fn join_refused(&self, community: CommunityId) -> Option<&'static str> {
        let connected = self
            .links
            .values()
            .any(|l| l.community == Some(community) && l.session.welcome().is_some());
        if connected {
            return Some("already a member of this community");
        }
        self.owns(community)
            .then_some("this device holds the community's root key: it is its owner")
    }

    /// Whether this device holds `community`'s root key (readable or not).
    fn owns(&self, community: CommunityId) -> bool {
        self.store.has_key(&community, "root.key")
    }

    fn drop_membership(&mut self, community: CommunityId, keep: Option<i64>) {
        let friends: Vec<i64> = self
            .links
            .values()
            .filter(|l| l.community == Some(community) && Some(l.friend) != keep)
            .map(|l| l.friend)
            .collect();
        for friend in friends {
            if let Some(link) = self.links.remove(&friend) {
                fail_waiters(link.waiters, || Error::Closed);
            }
            let _ = self.sx.remove_friend(friend);
        }
        self.moves.remove(&community);
        if let Ok(mut cache) = self.cache.lock() {
            cache.remove(&community);
        }
        // Nothing saved is fine: a join of a community never held here has nothing to drop.
        // A root key is never dropped: an owner cannot leave or be removed, and its join is
        // refused before it is sent.
        if !self.owns(community) {
            let _ = self.store.remove(&community);
        }
        self.pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&community);
        crate::voice::end(&self.voice, community);
    }
}
