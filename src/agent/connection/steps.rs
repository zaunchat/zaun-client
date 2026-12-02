//! The handshake step each status waits on, sent from the status alone so that `Up`, a tick or a restart resumes it (Agent.hs `newConnSrv`, `joinConnSrv`, `allowConnection'`).
use crate::smp::{Request, SmpServer};
use crate::store::Store;

use super::queues::{new_request, skey_request};
use crate::agent::client::{AgentClient, ConnId, OpKind};
use crate::agent::error::{AgentError, Result};
use crate::agent::links::{ConnShortLink, ConnectionLink};
use crate::agent::records::{ConnRecord, ConnStatus};
use crate::agent::short_link::contact_short_link_kdf;

impl AgentClient {
    /// Sends what the connection waits for: its handshake step, its SUB, the head of its sends.
    pub(crate) fn drive(&mut self, store: &mut Store, id: ConnId) {
        if let Err(err) = self.drive_step(id) {
            self.emit(crate::agent::client::AgentEvent::Err { conn: id, err });
        }
        self.drive_reply_queue(id);
        self.drive_sub(id);
        self.kick(store, id);
    }

    pub(super) fn drive_step(&mut self, id: ConnId) -> Result<()> {
        let now = self.now();
        let c = self.conn(id)?;
        if c.step.in_flight || c.step.retry_at > now {
            return Ok(());
        }
        // The reply queue's NEW went beside the LGET or the SKEY: its answer, not a second NEW,
        // comes next.
        let making = matches!(c.rec.status, ConnStatus::Applying | ConnStatus::Replying);
        if making && c.step.reply_in_flight {
            return Ok(());
        }
        let Some((kind, server, request)) = self.step_request(&c.rec)? else {
            return Ok(());
        };
        // NEW and LSET are on our own relay; every other step acts on someone else's queue.
        let sent = if matches!(kind, OpKind::NewQueue | OpKind::Lset) {
            self.request(id, kind, &server, request)
        } else {
            self.request_to_peer(id, kind, &server, request)
        };
        let retry_at = self.step_retry_after();
        let lset = (kind == OpKind::Lset)
            .then(|| c_link_update(self, id))
            .flatten();
        let c = self.conn_mut(id)?;
        c.step.lset_sent = lset;
        c.step.in_flight = sent;
        c.step.retry_at = if sent { 0 } else { retry_at };
        Ok(())
    }

    pub(super) fn step_request(
        &self,
        rec: &ConnRecord,
    ) -> Result<Option<(OpKind, SmpServer, Request)>> {
        let missing = || AgentError::Prohibited("connection record without its queue");
        Ok(Some(match rec.status {
            ConnStatus::Creating
            | ConnStatus::Replying
            | ConnStatus::Addressing
            | ConnStatus::Applying => {
                let rq = rec.rcv.as_ref().ok_or_else(missing)?;
                let link = rec.new_link.as_ref().filter(|_| {
                    matches!(rec.status, ConnStatus::Creating | ConnStatus::Addressing)
                });
                let contact = rec.status == ConnStatus::Addressing;
                let auth = self.basic_auth(&rq.server);
                (
                    OpKind::NewQueue,
                    rq.server.clone(),
                    new_request(rq, link, contact, auth)?,
                )
            }
            ConnStatus::Requesting => {
                let req = rec.request.as_ref().ok_or_else(missing)?;
                let body = req.body.clone().ok_or_else(missing)?;
                let cmd = crate::smp::Command::Send {
                    notification: true,
                    body,
                };
                // An address queue is not secured: the request goes unsigned.
                let send = Request::new(cmd, req.queue.address.sender_id.clone(), None);
                (OpKind::Request, req.queue.address.server.clone(), send)
            }
            ConnStatus::Securing | ConnStatus::Allowing => {
                let sq = rec.snd.as_ref().ok_or_else(missing)?;
                (OpKind::Skey, sq.server.clone(), skey_request(sq)?)
            }
            ConnStatus::Resolving => {
                let (server, link_id) = short_target(rec)?;
                match rec.lkey.as_ref() {
                    Some(key) => {
                        let cmd = crate::smp::Command::Lkey(key.public()?);
                        let request = Request::new(cmd, link_id, Some(key.clone()));
                        (OpKind::Lkey, server, request)
                    }
                    // A contact link is read without securing anything.
                    None => {
                        let request = Request::new(crate::smp::Command::Lget, link_id, None);
                        (OpKind::Lget, server, request)
                    }
                }
            }
            ConnStatus::Address => match Self::lset_request(rec) {
                Some((server, request)) => (OpKind::Lset, server, request),
                None => return Ok(None),
            },
            ConnStatus::Invited
            | ConnStatus::Confirmed
            | ConnStatus::Accepting
            | ConnStatus::Joined
            | ConnStatus::Active => return Ok(None),
        }))
    }

    /// The configured password of `server`: records keep only the address.
    pub(super) fn basic_auth(&self, server: &SmpServer) -> Option<String> {
        let s = self.cfg.servers.iter().find(|s| *s == server)?;
        s.basic_auth.clone()
    }
}

/// The server and link id of a joiner's unresolved short link.
pub(crate) fn short_target(rec: &ConnRecord) -> Result<(SmpServer, Vec<u8>)> {
    let link = rec
        .link
        .as_deref()
        .ok_or(AgentError::Prohibited("no link to resolve"))?;
    match ConnectionLink::parse(link)? {
        ConnectionLink::Short(ConnShortLink::Invitation {
            server, link_id, ..
        }) => Ok((server, link_id)),
        ConnectionLink::Short(ConnShortLink::Contact {
            server, link_key, ..
        }) => Ok((server, contact_short_link_kdf(&link_key)?.0)),
        ConnectionLink::Full(_) => Err(AgentError::Prohibited("not a short link")),
    }
}

/// The pending link data of `id`, as the LSET just sent carries it.
fn c_link_update(a: &AgentClient, id: ConnId) -> Option<Vec<u8>> {
    a.conn(id).ok()?.rec.link_update.clone()
}
