//! Queue a message: take its ratchet step as the next in our chain, and store the step, the message and the ratchet together before the first attempt (Agent.hs `sendMessage'`, `enqueueMessageB`).
use crate::encoding::Version;
use crate::ratchet::{PqEncryption, Ratchet};
use crate::store::Store;

use super::body::{deferred_envelope, finish};
use crate::agent::client::{AgentClient, AgentMsgId, ConnId};
use crate::agent::error::{AgentError, Result};
use crate::agent::message::AMessage;
use crate::agent::records::{
    Batch, ConnRecord, ConnStatus, PendingSend, SendBody, SendKind, SentMsg,
};

impl AgentClient {
    /// `body` is chat's message bytes; `pq` turns the KEM on or off from this message (chat
    /// passes its connection's `pqEncryption`). `Sent` follows when the server takes it, or `Merr`.
    pub fn send(
        &mut self,
        store: &mut Store,
        conn: ConnId,
        pq: PqEncryption,
        body: Vec<u8>,
    ) -> Result<AgentMsgId> {
        if self.conn(conn)?.rec.status != ConnStatus::Active {
            return Err(AgentError::Prohibited("send before CON"));
        }
        self.enqueue_message(store, conn, AMessage::AMsg(body), SendKind::Msg, Some(pq))
    }

    pub(crate) fn enqueue_message(
        &mut self,
        store: &mut Store,
        id: ConnId,
        msg: AMessage,
        kind: SendKind,
        pq: Option<PqEncryption>,
    ) -> Result<AgentMsgId> {
        let (mut rec, ratchet) = self.editable(id)?;
        let mut ratchet = ratchet.ok_or(AgentError::Prohibited("no ratchet"))?;
        rec.ensure_can_send()?;
        // `sendMessagesB_`: PQ support, once asked for, stays on.
        if pq == Some(PqEncryption::ON) {
            rec.pq = true;
        }
        if rec.snd.is_none() {
            return Err(AgentError::Prohibited("no send queue"));
        }
        let v = self.envelope_agent_version();
        let body = SendBody::Deferred(deferred_envelope(&mut rec, &mut ratchet, msg, v, pq)?);
        let snd_msg_id = rec.chain.snd_id;
        let mut b = Batch::default();
        if kind == SendKind::Msg {
            let sent = SentMsg {
                msg_id: AgentMsgId(rec.last_id + 1),
                hash: rec.chain.snd_hash.clone(),
            };
            b.sent(id, snd_msg_id, &sent)?;
        }
        self.enqueue_built(store, rec, ratchet, kind, body, b)
    }

    /// Stores a SEND body with the ratchet step that made it, then starts sending.
    pub(crate) fn enqueue_built(
        &mut self,
        store: &mut Store,
        mut rec: ConnRecord,
        ratchet: Ratchet,
        kind: SendKind,
        body: impl Into<SendBody>,
        mut b: Batch,
    ) -> Result<AgentMsgId> {
        rec.last_id += 1;
        let (conn, id) = (rec.id, AgentMsgId(rec.last_id));
        let created_at = self.now();
        b.pending(
            conn,
            &PendingSend {
                id,
                kind,
                body: body.into(),
                created_at,
            },
        )?;
        self.save(store, rec, Some(ratchet), b)?;
        self.conn_mut(conn)?.sends.push_back(id);
        self.kick(store, conn);
        Ok(id)
    }
}

/// The next agent message of our chain as an envelope, before the per-queue box; moves the chain on.
/// `pq`: `Some` for chat's messages, `None` (keep the KEM as it is) for the agent's own.
pub(crate) fn agent_envelope(
    rec: &mut ConnRecord,
    ratchet: &mut Ratchet,
    msg: AMessage,
    agent_version: Version,
    pq: Option<PqEncryption>,
) -> Result<Vec<u8>> {
    finish(&deferred_envelope(rec, ratchet, msg, agent_version, pq)?)
}
