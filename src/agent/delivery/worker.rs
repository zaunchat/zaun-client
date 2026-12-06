//! Sending a connection's queued messages one at a time, in order, with retries (Agent.hs `runSmpQueueMsgDelivery`).
use crate::smp::{Command, ErrorType, Request, Response, SmpError};
use crate::store::Store;

use super::body::send_body;
use super::retry::RetryMode;
use crate::agent::client::{
    AgentClient, AgentEvent, AgentMsgId, ConnId, OpKind, is_host_error, is_temporary,
};
use crate::agent::error::{AgentError, Result};
use crate::agent::records::{self, PendingSend, SendKind};

impl AgentClient {
    /// Sends the head of the connection's queue unless one is in flight or waiting for its retry.
    pub(crate) fn kick(&mut self, store: &mut Store, id: ConnId) {
        self.drive_switch(store, id);
        let now = self.now();
        let Some(c) = self.conns.get(&id) else { return };
        let Some(&head) = c.sends.front() else { return };
        let Some(sq) = c
            .rec
            .snd
            .clone()
            .filter(|_| !c.send.in_flight && c.send.next_at <= now)
        else {
            return;
        };
        let p = match records::load::<PendingSend>(store, &records::send_key(id, head)) {
            Ok(Some(p)) => p,
            Ok(None) => {
                self.pop_send(id);
                return self.kick(store, id);
            }
            Err(err) => return self.emit(AgentEvent::Err { conn: id, err }),
        };
        if self.expired(id, &p, now) {
            if let Err(err) = self.drop_send(store, id, &p, AgentError::Expired) {
                self.emit(AgentEvent::Err { conn: id, err });
            }
            return self.kick(store, id);
        }
        let notification = p.kind.notifies();
        // The connection's own queue, not the copy, so the e2e secret it works out stays with it.
        let Some(own) = self.conns.get(&id).and_then(|c| c.rec.snd.as_ref()) else {
            return;
        };
        let body = match send_body(p.body.clone(), own) {
            Ok(body) => body,
            Err(err) => {
                if let Err(err) = self.drop_send(store, id, &p, err) {
                    self.emit(AgentEvent::Err { conn: id, err });
                }
                return self.kick(store, id);
            }
        };
        let cmd = Command::Send { notification, body };
        let request = Request::new(cmd, sq.snd_id.clone(), Some(sq.auth.clone()));
        if self.request_to_peer(id, OpKind::Send(head), &sq.server, request) {
            if let Some(c) = self.conns.get_mut(&id) {
                c.send.in_flight = true;
            }
        } else {
            self.schedule_retry(id, RetryMode::Fast);
        }
    }

    pub(crate) fn on_send_answer(
        &mut self,
        store: &mut Store,
        id: ConnId,
        msg: AgentMsgId,
        answer: Result<Response, SmpError>,
    ) -> Result<()> {
        self.conn_mut(id)?.send.in_flight = false;
        let Some(p) = records::load::<PendingSend>(store, &records::send_key(id, msg))? else {
            return Ok(());
        };
        match answer {
            Ok(_) => self.on_sent(store, id, &p)?,
            Err(SmpError::Server(ErrorType::Quota)) if p.kind == SendKind::Confirmation => {
                self.drop_send(store, id, &p, AgentError::NotAvailable)?;
            }
            Err(e @ SmpError::Server(ErrorType::Quota)) => {
                if p.kind == SendKind::Msg {
                    let err = e.into();
                    self.emit(AgentEvent::Mwarn {
                        conn: id,
                        msg_id: p.id,
                        err,
                    });
                }
                self.schedule_retry(id, RetryMode::Slow);
            }
            // Expiry is judged when the attempt fails, as `runSmpQueueMsgDelivery` does, not only
            // when the retry comes round.
            Err(e) if is_temporary(&e) && self.expired(id, &p, self.now()) => {
                self.drop_send(store, id, &p, AgentError::Expired)?;
            }
            Err(e) if is_temporary(&e) => {
                // A relay that cannot be reached this way may never be; the sender is told each time.
                if is_host_error(&e) && p.kind == SendKind::Msg {
                    let err = e.into();
                    self.emit(AgentEvent::Mwarn {
                        conn: id,
                        msg_id: p.id,
                        err,
                    });
                }
                self.schedule_retry(id, RetryMode::Fast);
            }
            // AUTH and the other refusals: the queue will not take this message.
            Err(e) => self.drop_send(store, id, &p, e.into())?,
        }
        self.kick(store, id);
        Ok(())
    }
}
