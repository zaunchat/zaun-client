//! Sending a connection's queued messages in order, several in flight on a direct route, with retries (Agent.hs `runSmpQueueMsgDelivery`).
use crate::smp::{Command, Request};
use crate::store::Store;

use super::body::send_body;
use super::retry::RetryMode;
use crate::agent::client::{AgentClient, AgentEvent, AgentMsgId, ConnId, Flying, OpKind};
use crate::agent::records::{self, ConnStatus, PendingSend};

/// SENDs of one connection in flight at once. simplexmq sends one and waits for its answer,
/// so a message queued right behind another waits a relay round trip. A relay takes one
/// client's commands in order and answers them in order, so a message behind another may go
/// before that answer: the queue still gets them in order, and a failure answers every one
/// sent after it on the same session the same way (the relay took a prefix of them).
pub(crate) const SEND_WINDOW: usize = 8;

/// SENDs in flight behind another, all connections together: past this a connection sends
/// one at a time again, so a host with many connections stays far below a relay session's
/// `max_pending` (1024).
pub(crate) const PIPELINED_MAX: usize = 256;

impl AgentClient {
    /// Sends the connection's queued messages that may go now: the head unless it waits for
    /// its retry, and behind it more while [`AgentClient::pipelines`] allows.
    pub(crate) fn kick(&mut self, store: &mut Store, id: ConnId) {
        self.drive_switch(store, id);
        while self.send_next(store, id) {}
    }

    /// Sends the first queued message not in flight, if it may go; whether to look again.
    fn send_next(&mut self, store: &mut Store, id: ConnId) -> bool {
        let now = self.now();
        let Some(c) = self.conns.get(&id) else {
            return false;
        };
        let flying = c.send.in_flight.len();
        // The first not in flight: right behind those in flight, or before one still out when
        // it failed first (it then waits for that one's answer: a retry is pending).
        let in_flight = |m: &AgentMsgId| c.send.in_flight.iter().any(|f| f.msg == *m);
        let behind_lane = c.send.in_flight.back().map(|f| f.lane);
        let Some(&next) = c.sends.iter().find(|m| !in_flight(m)) else {
            return false;
        };
        if c.send.next_at > now || (flying > 0 && !self.pipelines(id)) {
            return false;
        }
        let Some(sq) = c.rec.snd.clone() else {
            return false;
        };
        let p = match records::load::<PendingSend>(store, &records::send_key(id, next)) {
            Ok(Some(p)) => p,
            Ok(None) => {
                self.pop_send(id, next);
                return true;
            }
            Err(err) => {
                self.emit(AgentEvent::Err { conn: id, err });
                return false;
            }
        };
        if self.expired(id, &p, now) {
            return self.dropped(store, id, &p, crate::agent::error::AgentError::Expired);
        }
        let notification = p.kind.notifies();
        // The connection's own queue, not the copy, so the e2e secret it works out stays with it.
        let Some(own) = self.conns.get(&id).and_then(|c| c.rec.snd.as_ref()) else {
            return false;
        };
        let body = match send_body(p.body.clone(), own) {
            Ok(body) => body,
            Err(err) => return self.dropped(store, id, &p, err),
        };
        let cmd = Command::Send { notification, body };
        let request = Request::new(cmd, sq.snd_id.clone(), Some(sq.auth.clone()));
        let kind = OpKind::Send(next);
        let went = match behind_lane {
            // Behind others only on their connection; else it waits for their answers, which
            // also tell what became of a connection that failed meanwhile.
            Some(lane) => self.request_on(id, kind, &sq.server, request, Some(lane)),
            None if self.should_proxy(&sq.server) => self
                .request_to_peer(id, kind, &sq.server, request)
                .then_some(false),
            None => self.request_on(id, kind, &sq.server, request, None),
        };
        let Some(lane) = went else {
            if behind_lane.is_none() {
                self.schedule_retry(id, RetryMode::Fast);
            }
            return false;
        };
        let behind = behind_lane.is_some();
        self.pipelined += usize::from(behind);
        if let Some(c) = self.conns.get_mut(&id) {
            c.send.in_flight.push_back(Flying {
                msg: next,
                behind,
                lane,
            });
        }
        true
    }

    /// Whether a message may go while others of the connection wait for their answers: an
    /// active connection, not between queues, sending straight to the relay (a proxy forwards
    /// each command on its own, out of order), with no retry pending and room in the window.
    fn pipelines(&self, id: ConnId) -> bool {
        let Some(c) = self.conns.get(&id) else {
            return false;
        };
        let direct = c
            .rec
            .snd
            .as_ref()
            .is_some_and(|sq| !self.should_proxy(&sq.server));
        c.rec.status == ConnStatus::Active
            && c.rec.switch.is_none()
            && c.send.retry.is_none()
            && direct
            && c.send.in_flight.len() < SEND_WINDOW
            && self.pipelined < PIPELINED_MAX
    }

    /// Gives up on `p` before it went; whether to look for the next.
    fn dropped(
        &mut self,
        store: &mut Store,
        id: ConnId,
        p: &PendingSend,
        err: crate::agent::error::AgentError,
    ) -> bool {
        match self.drop_send(store, id, p, err) {
            Ok(()) => true,
            Err(err) => {
                self.emit(AgentEvent::Err { conn: id, err });
                false
            }
        }
    }
}
