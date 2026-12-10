//! Connections that do not mend by waiting: a saved community whose host's welcome does not
//! come (while relays are reachable), whose host's messages fail to decrypt, or whose
//! post-quantum did not come back is reported, then repaired with a new ratchet (SimpleX's
//! "fix connection", forced) and a new hello, again later each time until its welcome comes.
//! The application can ask for a repair at once (`Request::Repair`).

use simplex_client::ChatRef;
use simplex_client::types::Request as SxRequest;
use simplex_client::types::model::SyncStatus;
use zaun_community_protocol::client::SessionState;
use zaun_community_protocol::ids::CommunityId;

use super::run::Driver;
use super::state::Purpose;
use crate::event::Event;
use crate::health::{ConnectionProblem, WELCOME_WAIT_MS};

/// The wait after the first repair for the welcome; doubled after each, up to [`REPAIR_WAIT_CAP_MS`].
pub(crate) const REPAIR_WAIT_MS: u64 = 2 * 60_000;
/// The longest wait between repairs.
pub(crate) const REPAIR_WAIT_CAP_MS: u64 = 60 * 60_000;

/// One connection's health, kept with its link.
#[derive(Debug, Default)]
pub(crate) struct Health {
    /// Since when a saved community waits for its welcome.
    pub(crate) waiting_since: Option<u64>,
    pub(crate) last_heard: Option<u64>,
    pub(crate) ratchet: Option<SyncStatus>,
    pub(crate) undecryptable: u32,
    /// Repairs since the connection last worked.
    pub(crate) repairs: u32,
    pub(crate) next_repair: Option<u64>,
    pub(crate) problem: Option<ConnectionProblem>,
}

fn wait_after(repairs: u32) -> u64 {
    let doublings = repairs.saturating_sub(1).min(16);
    REPAIR_WAIT_MS
        .saturating_mul(1 << doublings)
        .min(REPAIR_WAIT_CAP_MS)
}

impl Driver {
    /// Finds the saved community's link: bound, and resumed rather than joining or moving.
    pub(super) fn saved_link(&self, friend: i64) -> Option<CommunityId> {
        let link = self.links.get(&friend)?;
        matches!(link.purpose, None | Some(Purpose::Resume))
            .then_some(link.community)
            .flatten()
    }

    /// Reports `problem` once, until the connection works again; the first repair goes now.
    pub(super) fn report(&mut self, friend: i64, problem: ConnectionProblem) {
        let now = self.now();
        let Some(community) = self.saved_link(friend) else {
            return;
        };
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        if link.health.problem.is_some() {
            return;
        }
        link.health.problem = Some(problem.clone());
        link.health.next_repair.get_or_insert(now);
        self.emit(Event::Warning(format!(
            "the connection to a community's host has a problem: {problem:?}"
        )));
        self.emit(Event::ConnectionProblem { community, problem });
    }

    /// A new ratchet with the host (forced), told as a repair; the hello follows once the
    /// re-sync is through (`resynced`).
    pub(crate) fn repair(&mut self, friend: i64, manual: bool) {
        let now = self.now();
        let Some(community) = self.links.get(&friend).and_then(|l| l.community) else {
            return;
        };
        let asked = self.sx.request(SxRequest::SyncRatchet {
            chat: ChatRef::Direct(friend),
            member: None,
            force: true,
        });
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        link.health.repairs = link.health.repairs.saturating_add(1);
        let attempt = link.health.repairs;
        link.health.next_repair = Some(now.saturating_add(wait_after(attempt)));
        if let Err(e) = asked {
            let detail = format!("the repair could not start: {e}");
            return self.emit(Event::ConnectionBroken { community, detail });
        }
        self.emit(Event::ConnectionRepairing {
            community,
            manual,
            attempt,
        });
    }

    /// `Request::Repair`: a repair of `community`'s connection now.
    pub(crate) fn repair_now(&mut self, community: CommunityId) -> crate::Result<()> {
        let friend = (self.links.values())
            .find(|l| l.community == Some(community))
            .map(|l| l.friend)
            .ok_or(crate::Error::UnknownCommunity)?;
        self.repair(friend, true);
        Ok(())
    }

    /// Reports and repairs what waiting does not mend; runs with the other timers.
    pub(crate) fn repair_tick(&mut self, now: u64) {
        if self.offline {
            return;
        }
        let friends: Vec<i64> = self.links.keys().copied().collect();
        for friend in friends {
            if self.saved_link(friend).is_none() {
                continue;
            }
            let Some(link) = self.links.get(&friend) else {
                continue;
            };
            if *link.session.state() == SessionState::Ready && link.pq_off_since.is_none() {
                continue;
            }
            let h = &link.health;
            if let Some(off) = link.pq_off_since
                && now >= off.saturating_add(super::connect::PQ_WAIT_MS)
            {
                self.report(friend, ConnectionProblem::NoPostQuantum);
            } else if let Some(since) = h.waiting_since
                && link.pq_off_since.is_none()
                && now >= since.saturating_add(WELCOME_WAIT_MS)
            {
                let waited_ms = now - since;
                self.report(friend, ConnectionProblem::NoWelcome { waited_ms });
            }
            let Some(link) = self.links.get(&friend) else {
                continue;
            };
            if link.health.next_repair.is_some_and(|at| now >= at) {
                if link.health.repairs > 0
                    && let Some(community) = link.community
                {
                    let detail = "the last repair did not bring the host's welcome back".into();
                    self.emit(Event::ConnectionBroken { community, detail });
                }
                self.repair(friend, false);
            }
        }
    }
}
