//! Commands sent and not yet answered, by tag: what to continue when the tagged reply arrives.
use std::collections::HashMap;

use super::ids::{AgentMsgId, ConnId};
use crate::smp::SmpServer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpKind {
    /// NEW of an invitation queue or of the joiner's reply queue.
    NewQueue,
    Lkey,
    /// LGET of a contact short link: public, nothing is secured.
    Lget,
    /// NEW of a joiner's reply queue, sent while the address's short link is still resolving.
    ReplyQueue,
    /// SEND of our request to an address queue.
    Request,
    /// LSET of new user data for our own address's link.
    Lset,
    /// SKEY on the peer's queue, by either side.
    Skey,
    Sub,
    Ack,
    Send(AgentMsgId),
    Del,
    /// A queue rotation's own request (SKEY, the confirmation, QEND on the old queue), tagged with
    /// its queue's `switch_tag` so that an answer for a replaced switch is not taken for the current one.
    Switch(u64),
}

#[derive(Debug, Clone)]
pub(crate) struct Op {
    pub conn: ConnId,
    pub kind: OpKind,
    pub server: SmpServer,
}

#[derive(Default)]
pub(crate) struct Ops {
    next: u64,
    /// Eviction: an entry leaves with its reply, which smp sends for every tagged request
    /// (an error when the session ends); `forget_server` drops those of a closed connection.
    map: HashMap<u64, Op>,
}

impl Ops {
    pub(crate) fn next_tag(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub(crate) fn insert(&mut self, tag: u64, op: Op) {
        self.map.insert(tag, op);
    }

    /// Whether a NEW made for `conn` still waits for its answer.
    pub(crate) fn new_pending(&self, conn: ConnId) -> bool {
        self.map
            .values()
            .any(|o| o.conn == conn && matches!(o.kind, OpKind::NewQueue | OpKind::ReplyQueue))
    }

    pub(crate) fn take(&mut self, tag: u64) -> Option<Op> {
        self.map.remove(&tag)
    }

    pub(crate) fn servers(&self) -> impl Iterator<Item = SmpServer> + '_ {
        self.map.values().map(|op| op.server.clone())
    }

    pub(crate) fn forget_server(&mut self, keep: impl Fn(&SmpServer) -> bool) {
        self.map.retain(|_, op| keep(&op.server));
    }
}
