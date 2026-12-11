//! The relay's answer to one SEND: gone, given up, or tried again later (Agent.hs `runSmpQueueMsgDelivery`).
use crate::smp::{ErrorType, Response, SmpError};
use crate::store::Store;

use super::retry::RetryMode;
use crate::agent::client::{
    AgentClient, AgentEvent, AgentMsgId, ConnId, is_host_error, is_temporary,
};
use crate::agent::error::{AgentError, Result};
use crate::agent::records::{self, PendingSend, SendKind};

impl AgentClient {
    pub(crate) fn on_send_answer(
        &mut self,
        store: &mut Store,
        id: ConnId,
        msg: AgentMsgId,
        answer: Result<Response, SmpError>,
    ) -> Result<()> {
        self.landed(id, msg)?;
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
                self.retry_after_failure(id, RetryMode::Slow);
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
                self.retry_after_failure(id, RetryMode::Fast);
            }
            // AUTH and the other refusals: the queue will not take this message.
            Err(e) => self.drop_send(store, id, &p, e.into())?,
        }
        self.kick(store, id);
        Ok(())
    }

    /// `msg` is no longer in flight.
    fn landed(&mut self, id: ConnId, msg: AgentMsgId) -> Result<()> {
        let c = self.conn_mut(id)?;
        let Some(i) = c.send.in_flight.iter().position(|f| f.msg == msg) else {
            return Ok(());
        };
        if c.send.in_flight.remove(i).is_some_and(|f| f.behind) {
            self.pipelined = self.pipelined.saturating_sub(1);
        }
        Ok(())
    }

    /// Schedules the next attempt after a failed one, once for the messages that were out
    /// together: the others' failures, which follow, do not lengthen the wait.
    fn retry_after_failure(&mut self, id: ConnId, mode: RetryMode) {
        let now = self.now();
        if self.conns.get(&id).is_some_and(|c| c.send.next_at > now) {
            return;
        }
        self.schedule_retry(id, mode);
    }
}
