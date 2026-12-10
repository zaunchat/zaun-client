//! Re-syncs that nobody presses "fix connection" for. A connection whose messages keep failing
//! to decrypt (`Allowed`) re-syncs on the second failure in a row, and a re-sync that does not
//! complete (`Started` or `Agreed` with nothing through yet) is asked again, waiting longer each
//! time. simplex-chat leaves both to the user; a host, or a client with no such button, would
//! otherwise stay broken for ever (a peer restored from an older store sends only messages its
//! friend cannot decrypt, and never notices).

use std::collections::BTreeMap;

use crate::agent::resync::SyncState;
use crate::types::model::{ChatNotice, SyncStatus};

use super::conn_event::By;
use crate::engine::agent_port::{AgentPort, ConnId};
use crate::engine::machine::Engine;

/// Failed messages in a row, with none decrypted between, that start a re-sync from `Allowed`.
/// One alone can be a stray earlier message; a second means every message fails.
pub const ALLOWED_STRIKES: u32 = 2;
/// How long the first re-sync may take before it is asked again; doubled after each try.
pub const RESYNC_WAIT_MS: i64 = 60_000;
/// The longest wait between tries.
pub const RESYNC_WAIT_CAP_MS: i64 = 30 * 60_000;

/// Connections whose ratchet is not `Ok`. Eviction: an entry leaves when its connection's
/// state is `Ok` again, or when the agent no longer knows the connection.
#[derive(Debug, Default)]
pub struct Repairs(BTreeMap<ConnId, Watch>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watch {
    /// Messages failed to decrypt `strikes` times in a row.
    Failing { strikes: u32 },
    /// A re-sync under way, asked for `tries` times by us; looked at again at `at`.
    Resyncing { tries: u32, at: i64 },
}

/// The wait after try `tries` (the first is 1).
fn wait_after(tries: u32) -> i64 {
    let doublings = tries.saturating_sub(1).min(16);
    RESYNC_WAIT_MS
        .saturating_mul(1 << doublings)
        .min(RESYNC_WAIT_CAP_MS)
}

impl<A: AgentPort> Engine<A> {
    /// The agent's `RSYNC`, before it is told in the chat.
    pub(super) fn watch_sync(&mut self, conn: &ConnId, state: SyncState) {
        let now = self.clock.wall_ms();
        let w = &mut self.repairs.0;
        match (state, w.get(conn).copied()) {
            (SyncState::Ok, _) => {
                w.remove(conn);
            }
            (SyncState::Allowed, None | Some(Watch::Failing { .. })) => {
                w.insert(*conn, Watch::Failing { strikes: 0 });
            }
            // A re-sync of ours goes on: its messages may fail until the peer answers.
            (SyncState::Allowed | SyncState::Required | SyncState::Started, Some(_)) => {}
            // `repair` takes it from here.
            (SyncState::Required | SyncState::Started, None) => {}
            (SyncState::Agreed, Some(Watch::Resyncing { tries, .. })) => {
                let at = now.saturating_add(wait_after(tries.max(1)));
                w.insert(*conn, Watch::Resyncing { tries, at });
            }
            (SyncState::Agreed, None | Some(Watch::Failing { .. })) => {
                let at = now.saturating_add(wait_after(1));
                w.insert(*conn, Watch::Resyncing { tries: 0, at });
            }
        }
    }

    /// A message on `conn` did not decrypt: the second in a row starts a re-sync.
    pub(super) fn strike(&mut self, conn: &ConnId) {
        let Some(Watch::Failing { strikes }) = self.repairs.0.get_mut(conn) else {
            return;
        };
        *strikes += 1;
        if *strikes >= ALLOWED_STRIKES {
            self.log
                .line(format_args!("messages keep failing to decrypt: re-syncing"));
            self.repair(conn);
        }
    }

    /// We asked for a re-sync on `conn`: it is looked at again after a while.
    pub(super) fn resync_asked(&mut self, conn: &ConnId) {
        let tries = match self.repairs.0.get(conn) {
            Some(Watch::Resyncing { tries, .. }) => tries.saturating_add(1),
            Some(Watch::Failing { .. }) | None => 1,
        };
        let at = self.clock.wall_ms().saturating_add(wait_after(tries));
        self.repairs.0.insert(*conn, Watch::Resyncing { tries, at });
    }

    /// After a restart: connections the store left mid re-sync or failing are watched again.
    pub(crate) fn watch_stored_syncs(&mut self) {
        let now = self.clock.wall_ms();
        let conns: Vec<ConnId> = self.state.conns.keys().copied().collect();
        for conn in conns {
            let watch = match self.agent.sync_state(&conn) {
                None | Some(SyncState::Ok) => continue,
                Some(SyncState::Allowed) => Watch::Failing { strikes: 0 },
                Some(SyncState::Required) => Watch::Resyncing { tries: 0, at: now },
                Some(SyncState::Started | SyncState::Agreed) => Watch::Resyncing {
                    tries: 1,
                    at: now.saturating_add(wait_after(1)),
                },
            };
            self.repairs.0.insert(conn, watch);
        }
    }

    /// When a re-sync is next looked at.
    pub(crate) fn next_repair_wake(&self) -> Option<i64> {
        self.repairs
            .0
            .values()
            .filter_map(|w| match w {
                Watch::Resyncing { at, .. } => Some(*at),
                Watch::Failing { .. } => None,
            })
            .min()
    }

    /// Asks again for each re-sync that did not complete in time.
    pub(crate) fn repair_tick(&mut self, now: i64) {
        let due: Vec<ConnId> = (self.repairs.0.iter())
            .filter(|(_, w)| matches!(w, Watch::Resyncing { at, .. } if *at <= now))
            .map(|(c, _)| *c)
            .collect();
        for conn in due {
            match self.agent.sync_state(&conn) {
                None | Some(SyncState::Ok) => {
                    self.repairs.0.remove(&conn);
                }
                Some(SyncState::Allowed | SyncState::Required) => self.repair(&conn),
                Some(SyncState::Started | SyncState::Agreed) => {
                    self.log
                        .line(format_args!("a re-sync did not complete: asking again"));
                    self.resync_again(&conn);
                }
            }
        }
    }

    /// A new ratchet offered again, with new keys (`force`), as the user's "fix connection".
    fn resync_again(&mut self, conn: &ConnId) {
        if let Err(e) = self.agent.synchronize_ratchet(&mut self.store, conn, true) {
            self.log
                .line(format_args!("a re-sync did not start: {}", e.detail()));
        }
        // Looked at again later even when refused: the connection may be busy now.
        self.resync_asked(conn);
        let told = self.conn_event(conn, By::User, |member| ChatNotice::RatchetSync {
            status: SyncStatus::Started,
            member,
        });
        if let Err(e) = told {
            self.log
                .line(format_args!("a re-sync was not told: {}", e.detail));
        }
    }
}
