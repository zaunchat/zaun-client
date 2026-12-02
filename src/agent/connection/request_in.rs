//! Requests arriving on an address, and the answer to each: accept joins the requester's invitation, reject forgets it (Agent.hs `smpInvitation`, `acceptContact'`, `rejectContact'`).
use crate::store::Store;

use crate::agent::client::{AgentClient, AgentEvent, ConnId};
use crate::agent::error::{AgentError, Result};
use crate::agent::links::{ConnectionLink, ConnectionRequestUri};
use crate::agent::records::{self, Batch, ConnStatus, StoredInvitation};

/// How long a request's ACK waits for the engine's answer before it goes alone.
pub(crate) const REQUEST_ACK_HOLD_MS: i64 = 2_000;

/// The request's id for the engine: the address's connection, then the request's number.
fn invitation_id(conn: ConnId, n: i64) -> Vec<u8> {
    [conn.0.to_be_bytes(), n.to_be_bytes()].concat()
}

fn parse_id(inv: &[u8]) -> Result<(ConnId, i64)> {
    let bad = || AgentError::Prohibited("unknown request");
    let (c, n) = inv.split_at_checked(8).ok_or_else(bad)?;
    let conn = i64::from_be_bytes(c.try_into().map_err(|_| bad())?);
    let n = i64::from_be_bytes(n.try_into().map_err(|_| bad())?);
    Ok((ConnId(conn), n))
}

impl AgentClient {
    /// A request on the address `id`: kept until answered, and told to the engine. Its ACK waits
    /// for the answer, at most [`REQUEST_ACK_HOLD_MS`]: it then shares a write with the answer's
    /// first commands, where a relay without `TCP_NODELAY` would hold back a reply sent apart
    /// (Agent.hs acks at once).
    pub(crate) fn on_contact_request(
        &mut self,
        store: &mut Store,
        id: ConnId,
        conn_req: &ConnectionRequestUri,
        conn_info: Vec<u8>,
        smp_msg_id: &[u8],
    ) -> Result<()> {
        // The relay sends a message again when its session ended before the ACK: a request
        // whose ACK is held is that one, already stored and told.
        let again = self
            .held_requests
            .iter()
            .any(|((addr, _), (msg, _))| *addr == id && msg.as_slice() == smp_msg_id);
        if again {
            return Ok(());
        }
        if self.conn(id)?.rec.status != ConnStatus::Address {
            return Err(AgentError::Prohibited(
                "request sent to a message connection",
            ));
        }
        let n = store.next_id("agent.inv")?;
        let stored = StoredInvitation {
            conn_req: conn_req.to_uri(),
            conn_info: conn_info.clone(),
        };
        let mut b = Batch::default();
        b.invitation(id, n, &stored)?;
        b.apply(store)?;
        let by = self.now().saturating_add(REQUEST_ACK_HOLD_MS);
        self.held_requests
            .insert((id, n), (smp_msg_id.to_vec(), by));
        self.emit(AgentEvent::Req {
            conn: id,
            inv_id: invitation_id(id, n),
            conn_info,
        });
        Ok(())
    }

    /// Joins the requester's invitation with `conn_info` (chat's `x.info`); the request is forgotten once that starts.
    pub fn accept_contact(
        &mut self,
        store: &mut Store,
        inv_id: &[u8],
        conn_info: Vec<u8>,
        pq: bool,
    ) -> Result<ConnId> {
        let (addr, n) = parse_id(inv_id)?;
        self.release_request(addr, n);
        let stored = self.stored_invitation(store, addr, n)?;
        let req = ConnectionRequestUri::parse(&stored.conn_req)?;
        let conn = self.join(store, &ConnectionLink::Full(req), conn_info, pq)?;
        self.forget_invitation(store, addr, n)?;
        Ok(conn)
    }

    /// Forgets the request and sends nothing: the requester is not told (`rejectContact'` without a reason).
    pub fn reject_contact(&mut self, store: &mut Store, inv_id: &[u8]) -> Result<()> {
        let (addr, n) = parse_id(inv_id)?;
        self.release_request(addr, n);
        self.stored_invitation(store, addr, n)?;
        self.forget_invitation(store, addr, n)
    }

    /// Sends the held ACK of request `n` on address `addr`.
    fn release_request(&mut self, addr: ConnId, n: i64) {
        if let Some((msg_id, _)) = self.held_requests.remove(&(addr, n)) {
            self.ack_queue(addr, &msg_id);
        }
    }

    /// Sends the held ACKs that waited [`REQUEST_ACK_HOLD_MS`] for an answer.
    pub(crate) fn release_overdue_requests(&mut self, now: i64) {
        let due: Vec<(ConnId, i64)> = self
            .held_requests
            .iter()
            .filter(|(_, (_, by))| *by <= now)
            .map(|(k, _)| *k)
            .collect();
        for (addr, n) in due {
            self.release_request(addr, n);
        }
    }

    fn stored_invitation(
        &self,
        store: &mut Store,
        addr: ConnId,
        n: i64,
    ) -> Result<StoredInvitation> {
        records::load(store, &records::invitation_key(addr, n))?
            .ok_or(AgentError::Prohibited("unknown request"))
    }

    fn forget_invitation(&self, store: &mut Store, addr: ConnId, n: i64) -> Result<()> {
        let mut b = Batch::default();
        b.delete(records::invitation_key(addr, n));
        b.apply(store)
    }
}
