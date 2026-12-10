//! What SimpleX tells of a connection (its ratchet re-sync state, a message that did not
//! decrypt), the hello again once a re-sync is through, the end of a problem at the welcome,
//! and the connection details the application reads.

use simplex_client::types::model::SyncStatus;
use zaun_community_protocol::client::SessionState;
use zaun_community_protocol::ids::CommunityId;

use super::run::Driver;
use crate::event::Event;
use crate::health::{ConnectionDetails, ConnectionProblem};

impl Driver {
    /// SimpleX told the connection's ratchet re-sync state. Once it is through, a saved
    /// community still waiting says hello again; one out of step is reported.
    pub(crate) fn sync_told(&mut self, friend: i64, status: SyncStatus) {
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        link.health.ratchet = Some(status);
        match status {
            SyncStatus::Ok => self.rehello(friend),
            SyncStatus::Allowed | SyncStatus::Required => {
                self.report(friend, ConnectionProblem::Undecryptable);
            }
            SyncStatus::Started | SyncStatus::Agreed => {}
        }
    }

    /// A message from the host did not decrypt.
    pub(crate) fn undecryptable(&mut self, friend: i64) {
        if let Some(link) = self.links.get_mut(&friend) {
            link.health.undecryptable = link.health.undecryptable.saturating_add(1);
        }
        self.report(friend, ConnectionProblem::Undecryptable);
    }

    /// A saved community still without its welcome says hello again now (a new nonce), once
    /// its connection can carry it: after a re-sync, or post-quantum back.
    pub(crate) fn rehello(&mut self, friend: i64) {
        if self.saved_link(friend).is_none() {
            return;
        }
        let Some(mut link) = self.links.remove(&friend) else {
            return;
        };
        if link.pq_off_since.is_none() && *link.session.state() == SessionState::AwaitingWelcome {
            self.hello(&mut link);
        }
        self.links.insert(friend, link);
    }

    /// The welcome verified: a problem reported is over.
    pub(crate) fn health_welcomed(&mut self, friend: i64) {
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let h = std::mem::take(&mut link.health);
        link.health.last_heard = h.last_heard;
        link.health.ratchet = h.ratchet;
        link.health.undecryptable = h.undecryptable;
        if (h.problem.is_some() || h.repairs > 0)
            && let Some(community) = link.community
        {
            self.emit(Event::ConnectionRepaired(community));
        }
    }

    /// What `Client::connection_details` reports for `community`.
    pub(crate) fn details(&self, community: CommunityId) -> Option<ConnectionDetails> {
        let link = self
            .links
            .values()
            .find(|l| l.community == Some(community))?;
        let pq = crate::sx::friend_pq(&self.sx, link.friend).unwrap_or(false);
        let h = &link.health;
        Some(ConnectionDetails {
            state: match link.session.state() {
                SessionState::Idle => "idle",
                SessionState::AwaitingWelcome => "connecting",
                SessionState::Ready => "ready",
                SessionState::Failed(_) => "failed",
            },
            waiting_since: h.waiting_since,
            last_heard: h.last_heard,
            post_quantum: pq && link.pq_off_since.is_none(),
            post_quantum_off_since: link.pq_off_since,
            offline: self.offline,
            ratchet: h.ratchet,
            undecryptable: h.undecryptable,
            repairs: h.repairs,
            next_repair: h.next_repair,
            problem: h.problem.clone(),
            last_refusal: self.last_refusal.clone(),
        })
    }
}
