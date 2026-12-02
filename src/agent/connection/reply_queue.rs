//! A join makes its reply queue early: through an address's short link NEW goes beside LGET, so the request leaves as soon as the link data is read (Agent.hs makes it after `getConnShortLink`); joining an invitation, NEW goes beside SKEY (Agent.hs makes it after `secureSndQueue`). Same relays, same commands.
use crate::smp::{Response, SmpError};
use crate::store::Store;

use super::queues::{del_request, new_request};
use crate::agent::client::{AgentClient, AgentEvent, ConnId, OpKind};
use crate::agent::error::{AgentError, Result};
use crate::agent::records::{Batch, ConnStatus};

impl AgentClient {
    /// Sends the NEW of the reply queue a resolving or securing join made, unless it is out.
    pub(super) fn drive_reply_queue(&mut self, id: ConnId) {
        let Ok(c) = self.conn(id) else { return };
        let early = matches!(c.rec.status, ConnStatus::Resolving | ConnStatus::Securing);
        if !early || c.step.reply_in_flight || c.step.drop_reply {
            return;
        }
        let Some(rq) = c.rec.rcv.as_ref().filter(|r| r.rcv_id.is_empty()) else {
            return;
        };
        let server = rq.server.clone();
        let request = match new_request(rq, None, false, self.basic_auth(&server)) {
            Ok(r) => r,
            Err(err) => return self.emit(AgentEvent::Err { conn: id, err }),
        };
        let sent = self.request(id, OpKind::ReplyQueue, &server, request);
        if let Ok(c) = self.conn_mut(id) {
            c.step.reply_in_flight = sent;
        }
    }

    /// The reply queue's NEW answered. While the link still resolves the queue is kept; once it
    /// has, the request is sealed and sent. A failed NEW leaves the queue to the request step,
    /// which makes it after LGET with its usual retries.
    pub(crate) fn on_reply_queue_answer(
        &mut self,
        store: &mut Store,
        id: ConnId,
        answer: std::result::Result<Response, SmpError>,
    ) -> Result<()> {
        let c = self.conn_mut(id)?;
        c.step.reply_in_flight = false;
        let dropped = std::mem::take(&mut c.step.drop_reply);
        let (mut rec, ratchet) = self.editable(id)?;
        let status = rec.status;
        let Ok(Response::Ids(ids)) = answer else {
            return match status {
                // The step that follows makes a new one, with its usual retries.
                ConnStatus::Resolving | ConnStatus::Securing => {
                    rec.rcv = None;
                    self.save(store, rec, None, Batch::default())
                }
                ConnStatus::Applying | ConnStatus::Replying => {
                    self.conn_mut(id)?.step.retry_at = 0;
                    self.drive(store, id);
                    Ok(())
                }
                // Only a resolving, securing or replying join sends this NEW.
                ConnStatus::Creating
                | ConnStatus::Invited
                | ConnStatus::Confirmed
                | ConnStatus::Allowing
                | ConnStatus::Accepting
                | ConnStatus::Joined
                | ConnStatus::Active
                | ConnStatus::Addressing
                | ConnStatus::Address
                | ConnStatus::Requesting => Ok(()),
            };
        };
        // SKEY answered first: the confirmation goes now.
        if status == ConnStatus::Replying && !dropped {
            return self.on_reply_created(store, id, ids);
        }
        let rq = rec.rcv.as_mut().ok_or(AgentError::Prohibited("no queue"))?;
        rq.rcv_id = ids.rcv_id;
        rq.snd_id = ids.snd_id;
        rq.server_dh = Some(ids.rcv_dh_key);
        match status {
            ConnStatus::Resolving if dropped => {
                if let Some(rq) = rec.rcv.take() {
                    self.request(id, OpKind::Del, &rq.server.clone(), del_request(&rq));
                }
                self.save(store, rec, None, Batch::default())
            }
            ConnStatus::Resolving | ConnStatus::Securing => {
                self.save(store, rec, None, Batch::default())?;
                self.conn_mut(id)?.sub.subscribed = true; // NEW subscribed it on this session
                Ok(())
            }
            ConnStatus::Applying => {
                self.conn_mut(id)?.sub.subscribed = true;
                self.seal_request(store, id, rec, ratchet)
            }
            // Only a resolving, securing, replying or applying join sends this NEW; a queue
            // nobody uses is deleted.
            ConnStatus::Creating
            | ConnStatus::Invited
            | ConnStatus::Confirmed
            | ConnStatus::Allowing
            | ConnStatus::Accepting
            | ConnStatus::Replying
            | ConnStatus::Joined
            | ConnStatus::Active
            | ConnStatus::Addressing
            | ConnStatus::Address
            | ConnStatus::Requesting => {
                if let Some(rq) = rec.rcv.as_ref() {
                    self.request(id, OpKind::Del, &rq.server.clone(), del_request(rq));
                }
                Ok(())
            }
        }
    }

    /// The address link failed for good: its reply queue is deleted now, or when its NEW answers.
    pub(super) fn abandon_reply_queue(&mut self, store: &mut Store, id: ConnId) -> Result<()> {
        let c = self.conn_mut(id)?;
        if c.rec.status != ConnStatus::Resolving || c.rec.rcv.is_none() {
            return Ok(());
        }
        if c.step.reply_in_flight {
            c.step.drop_reply = true;
            return Ok(());
        }
        let (mut rec, _) = self.editable(id)?;
        if let Some(rq) = rec.rcv.take().filter(|r| !r.rcv_id.is_empty()) {
            self.by_rcv.remove(&rq.rcv_id);
            self.request(id, OpKind::Del, &rq.server.clone(), del_request(&rq));
        }
        self.save(store, rec, None, Batch::default())
    }

    /// An answer for a connection deleted while it waited: the queue a NEW made for it is deleted.
    pub(crate) fn on_orphan_answer(
        &mut self,
        id: ConnId,
        kind: OpKind,
        answer: std::result::Result<Response, SmpError>,
    ) {
        if !matches!(kind, OpKind::NewQueue | OpKind::ReplyQueue) {
            return;
        }
        let Some(mut rq) = self.orphans.remove(&id) else {
            return;
        };
        if let Ok(Response::Ids(ids)) = answer {
            rq.rcv_id = ids.rcv_id;
            self.request(id, OpKind::Del, &rq.server.clone(), del_request(&rq));
        }
    }
}
