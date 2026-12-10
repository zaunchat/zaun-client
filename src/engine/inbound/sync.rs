//! A connection's ratchet-sync state changed (`RSYNC`): told in the chat, a required one started, and a friend's new ratchet has a new security code (Subscriber.hs `RSYNC`, `ratchetSyncEventItem`, `securityCodeChanged`; Commands.hs `APISyncContactRatchet`).

use crate::agent::resync::SyncState;
use crate::types::model::{ChatNotice, SyncStatus};

use super::conn_event::By;
use crate::engine::agent_port::{AgentPort, ConnId};
use crate::engine::error::Result;
use crate::engine::machine::Engine;

impl<A: AgentPort> Engine<A> {
    /// The agent reports `Allowed` and `Required` only with a decryption error, which chat shows
    /// as a decryption-error item, not a sync one; members are never verified here.
    pub(crate) fn on_ratchet_sync(&mut self, conn: &ConnId, state: SyncState) -> Result<()> {
        self.log.line(format_args!("a ratchet sync: {state:?}"));
        self.watch_sync(conn, state);
        let status = match state {
            SyncState::Ok => SyncStatus::Ok,
            SyncState::Agreed => SyncStatus::Agreed,
            SyncState::Required => {
                self.repair(conn);
                return Ok(());
            }
            SyncState::Allowed | SyncState::Started => return Ok(()),
        };
        self.conn_event(conn, By::Peer, |member| ChatNotice::RatchetSync {
            status,
            member,
        })?;
        if let (SyncState::Agreed, Some(friend)) = (state, self.state.friend_of(conn)) {
            return self.security_code_changed(friend);
        }
        Ok(())
    }

    /// The apps offer "fix connection" here and refuse to send until it is pressed; with no such
    /// button the re-sync starts at once, told as the user's like `APISyncContactRatchet`. The
    /// agent reports `Required` once per failure, and `Started` waits for the peer, so this
    /// cannot loop; one that does not complete is asked again (`self_repair.rs`).
    pub(super) fn repair(&mut self, conn: &ConnId) {
        if let Err(e) = self.agent.synchronize_ratchet(&mut self.store, conn, false) {
            self.log
                .line(format_args!("a re-sync did not start: {}", e.detail()));
            return;
        }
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

    /// SyncRatchet: the user asks for a new ratchet with a friend or a member, as the apps'
    /// "fix connection" (`APISyncContactRatchet`, `APISyncGroupMemberRatchet`); `force` asks
    /// even while the connection works.
    pub(crate) fn sync_ratchet(&mut self, conn: &ConnId, force: bool) -> Result<()> {
        self.agent
            .synchronize_ratchet(&mut self.store, conn, force)
            .map_err(|e| {
                crate::engine::error::fail(crate::engine::error::Code::RequestFailed, e.detail())
            })?;
        self.resync_asked(conn);
        self.conn_event(conn, By::User, |member| ChatNotice::RatchetSync {
            status: SyncStatus::Started,
            member,
        })
    }
}
