//! After a restart: every saved community gets a session on its existing host connection.

use std::sync::PoisonError;

use zaun_community_protocol::client::{ExpectedHost, Session, SessionConfig};
use zaun_community_protocol::command::object::Binding;

use super::connect::{dialled, session_config};
use super::run::Driver;
use super::state::{Link, Purpose};
use crate::cache::CommunityData;
use crate::event::Event;
use crate::store::{Saved, SavedAccepted, SavedPair};

/// A saved community's session before its hello: [`resume_config`], the saved cursors, and
/// the host incarnation they belong to. A welcome from the same host with another
/// incarnation (a restored backup) then drops the cursors and restarts the streams (§6.3).
pub(crate) fn resumed_session(saved: &Saved, pair: Option<SavedPair>) -> Session {
    let mut s = Session::new(resume_config(saved, pair));
    s.set_incarnation(saved.incarnation);
    s.cursors_mut().set_member(saved.member_seq);
    for (channel, seq) in &saved.channel_seqs {
        s.cursors_mut().set_channel(*channel, *seq);
    }
    s
}

/// A saved community's session: its host and community pinned, dialled at the saved address,
/// bound, with the anti-rollback floor and the pair and chain it verified.
pub(crate) fn resume_config(saved: &Saved, pair: Option<SavedPair>) -> SessionConfig {
    session_config(ExpectedHost::Id(saved.host_id), |c| {
        c.community_id = Some(saved.community_id);
        c.dialled = dialled(saved.address.as_deref());
        c.binding = Some(Binding {
            community_id: saved.community_id,
            member_id: saved.member_id,
        });
        c.accepted = saved.accepted.as_ref().map(SavedAccepted::state);
        if let Some(p) = pair {
            c.rotations = p.rotations;
            c.held_pair = Some((p.descriptor, p.delegation));
        }
    })
}

impl Driver {
    pub(crate) fn restore(&mut self) {
        for saved in self.store.load_all() {
            self.pins
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(saved.community_id, saved.pins.clone());
            let owner = self.store.load_key(&saved.community_id, "root.key").is_ok();
            if let Some(moving) = &saved.moving {
                if let Ok(mut cache) = self.cache.lock() {
                    let c = CommunityData::new(saved.community_id, saved.member_id, owner);
                    cache.insert(saved.community_id, c);
                }
                self.resume_move(&saved, moving);
                continue;
            }
            self.outbox_load(saved.community_id);
            let Some(ready) = crate::sx::friend_ready(&self.sx, saved.friend) else {
                self.emit(Event::Disconnected(saved.community_id));
                continue;
            };
            let pair = self.store.load_pair(&saved.community_id);
            let pair_saved = pair.as_ref().map(|p| {
                let hash = zaun_community_protocol::crypto::content_hash(&p.descriptor.bytes);
                (hash, p.rotations.len())
            });
            let s = resumed_session(&saved, pair);
            let mut c = CommunityData::new(saved.community_id, saved.member_id, owner);
            self.load_expressions(&mut c);
            if let Ok(mut cache) = self.cache.lock() {
                cache.insert(saved.community_id, c);
            }
            let mut link = Link::new(saved.friend, s, Some(Purpose::Resume));
            link.community = Some(saved.community_id);
            // The wait for the welcome starts now, whether the connection is ready or not.
            link.health.waiting_since = Some(self.now());
            link.address.clone_from(&saved.address);
            link.pair_saved = pair_saved;
            if ready {
                self.hello(&mut link);
            }
            self.links.insert(saved.friend, link);
        }
    }
}
