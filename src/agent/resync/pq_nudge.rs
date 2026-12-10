//! Post-quantum back after a re-sync. A new ratchet turns the KEM on both ways only after
//! several steps (a key proposed, accepted, and the acceptance answered), while a re-sync
//! exchanges one or two ratchet messages; a peer whose application sends nothing until the KEM
//! is back (Zaun holds everything, ADR-0017) would then wait for ever and close the connection.
//! So on a connection that has re-synced, a message received while the KEM is not yet on both
//! ways is answered with a content-free `EREADY`, which steps the peer's ratchet once more: at
//! most `MAX_NUDGES` until it is on. Not upstream: simplexmq leaves it to the next chat message.
use crate::ratchet::Ratchet;

use crate::agent::client::{AgentClient, AgentMsgId, ConnId};
use crate::agent::error::Result;
use crate::agent::message::AMessage;
use crate::agent::records::{Batch, ConnRecord};

/// Answers sent while the KEM stays off; reset once it is on both ways.
pub const MAX_NUDGES: u8 = 8;

/// Whether the KEM is on both ways (`pq_on`).
pub(crate) fn pq_both(r: &Ratchet) -> bool {
    r.pq_sending().0 && r.pq_receiving().0
}

impl AgentClient {
    /// After a message decrypted on `rec` with `ratchet`, which was `was_on` before: the
    /// `EREADY` to stage, if any. `answered` says the message is answered already (an
    /// `EREADY` to a ratchet made receiving). Queue the id once the batch is stored.
    pub(crate) fn pq_nudge(
        &mut self,
        rec: &mut ConnRecord,
        ratchet: &mut Ratchet,
        b: &mut Batch,
        (was_on, answered): (bool, bool),
    ) -> Option<AgentMsgId> {
        let wanted = rec.sync.is_some() && ratchet.pq_enabled().0;
        #[cfg(test)]
        let wanted = wanted && !self.no_pq_nudges;
        let conn = self.conn_mut(rec.id).ok()?;
        if pq_both(ratchet) {
            conn.pq_nudges = 0;
        }
        if was_on || answered || !wanted || conn.pq_nudges >= MAX_NUDGES {
            return None;
        }
        conn.pq_nudges += 1;
        let eready = AMessage::Eready(rec.chain.rcv_id);
        self.stage_agent_msg(rec, ratchet, b, eready).ok()
    }

    /// Queues the nudge staged into a batch that is stored now.
    pub(crate) fn queue_nudge(&mut self, conn: ConnId, nudge: Option<AgentMsgId>) -> Result<()> {
        match nudge {
            Some(id) => self.queue_staged(conn, &[id]),
            None => Ok(()),
        }
    }
}
