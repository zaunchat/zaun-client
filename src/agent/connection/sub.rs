//! SUB of a connection's receive queue on each new session (Agent.hs `subscribeConnections`),
//! again while the session stays up when a SUB failed, and once more after an `END` (up to
//! [`END_LIMIT`] in [`END_WINDOW_MS`]).
//!
//! A queue left unsubscribed on a session that stays up is a client that hears nothing on it
//! until the session drops, which on a quiet relay is never. Two ways got there: a SUB that timed
//! out on a slow relay (it waited for the next `Up`), and an `END` on the current session. The
//! relay sends `END` when a SUB on another connection takes the queue; after an outage that
//! other connection can be this client's own earlier one, whose SUB the relay read late from
//! a socket this client had already given up on. That connection then closes, and nobody holds
//! the queue. So `END` is answered with a SUB, a few times; past that, another client really
//! holds the queue and it is left to it for [`END_WINDOW_MS`] (or until the next session).
use crate::smp::{Response, SmpError};

use super::queues::sub_request;
use crate::agent::client::{
    AgentClient, AgentEvent, Conn, ConnId, END_LIMIT, END_WINDOW_MS, OpKind, is_temporary,
};
use crate::agent::error::{AgentError, Result};
use crate::agent::records::ConnStatus;

impl AgentClient {
    pub(super) fn drive_sub(&mut self, id: ConnId) {
        let Ok(c) = self.conn(id) else { return };
        let creating = matches!(
            c.rec.status,
            ConnStatus::Creating
                | ConnStatus::Replying
                | ConnStatus::Addressing
                | ConnStatus::Applying
        );
        let Some(rq) = c
            .rec
            .rcv
            .as_ref()
            .filter(|r| !r.rcv_id.is_empty() && !creating)
        else {
            return;
        };
        if c.sub.subscribed || c.sub.in_flight {
            return;
        }
        let (server, request) = (rq.server.clone(), sub_request(rq));
        let sent = self.request(id, OpKind::Sub, &server, request);
        let now = self.clock.now_ms();
        if let Ok(c) = self.conn_mut(id) {
            c.sub.in_flight = sent;
            if !sent {
                // The server is down (the next `Up` sends it) or the command was refused here.
                retry_later(c, now);
            }
        }
    }

    pub(crate) fn on_subscribed(&mut self, id: ConnId, answer: Result<Response, SmpError>) {
        let now = self.clock.now_ms();
        let Ok(c) = self.conn_mut(id) else { return };
        c.sub.in_flight = false;
        match answer {
            Ok(_) => {
                c.sub.subscribed = true;
                c.sub.retry_at = 0;
                c.sub.failures = 0;
            }
            // A failed SUB is sent again on the next `Up`, or by `on_tick` if the session stays
            // up; a refused one is reported.
            Err(e) if is_temporary(&e) => retry_later(c, now),
            Err(e) => {
                c.sub.retry_at = 0;
                let err = AgentError::Smp(e);
                self.emit(AgentEvent::Err { conn: id, err });
            }
        }
    }

    /// The relay ended the queue's subscription on its current session (`END`): subscribe
    /// again, unless it has happened [`END_LIMIT`] times in [`END_WINDOW_MS`].
    pub(crate) fn on_end(&mut self, id: ConnId) {
        let now = self.clock.now_ms();
        let Ok(c) = self.conn_mut(id) else { return };
        c.sub.subscribed = false;
        c.sub
            .ends
            .retain(|at| now.saturating_sub(*at) < END_WINDOW_MS);
        let again = c.sub.ends.len() < END_LIMIT;
        if again {
            c.sub.ends.push(now);
            c.sub.retry_at = now;
        } else {
            // Another client holds it; try again once the window has passed, so a relay that
            // keeps flapping cannot leave the queue unsubscribed for good.
            c.sub.retry_at = now.saturating_add(END_WINDOW_MS);
        }
        self.emit(AgentEvent::End {
            conn: id,
            resubscribing: again,
        });
        if again {
            self.drive_sub(id);
        }
    }

    /// Sends the SUBs whose retry is due: a failed one while its session stayed up, or one
    /// after an `END`.
    pub(crate) fn retry_subs(&mut self, now: i64) {
        let due: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, c)| {
                !c.sub.subscribed && !c.sub.in_flight && c.sub.retry_at > 0 && c.sub.retry_at <= now
            })
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.drive_sub(id);
        }
    }
}

/// First retry after this long; each failure in a row doubles it, up to [`SUB_RETRY_MAX_MS`].
const SUB_RETRY_MS: i64 = 5_000;
const SUB_RETRY_MAX_MS: i64 = 60_000;

fn retry_later(c: &mut Conn, now: i64) {
    let shift = c.sub.failures.min(4);
    c.sub.failures = c.sub.failures.saturating_add(1);
    c.sub.retry_at = now.saturating_add((SUB_RETRY_MS << shift).min(SUB_RETRY_MAX_MS));
}
