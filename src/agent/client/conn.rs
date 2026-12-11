//! A loaded connection: its record and ratchet, and what is in flight for it; only the record and ratchet are stored.
use std::collections::VecDeque;

use crate::ratchet::Ratchet;

use super::ids::AgentMsgId;
use crate::agent::delivery::Retry;
use crate::agent::records::ConnRecord;

/// A SEND waiting for the relay's answer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Flying {
    pub msg: AgentMsgId,
    /// It went behind another of its connection (`AgentClient::pipelined`).
    pub behind: bool,
    /// It went on the server's SEND connection (`Servers::send_on`); one behind it must too.
    pub lane: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SendState {
    /// The SENDs waiting for the relay's answer, oldest first: always the first of `sends`,
    /// in order, but for one that failed while later ones were out. Eviction: its answer,
    /// which every SEND gets (an error when the session ends first).
    pub in_flight: VecDeque<Flying>,
    pub retry: Option<Retry>,
    /// Wall-clock ms before which the head is not tried again.
    pub next_at: i64,
}

#[derive(Debug, Default)]
pub(crate) struct StepState {
    /// The NEW, LKEY or SKEY of the current status is waiting for its answer.
    pub in_flight: bool,
    pub retry_at: i64,
    /// The user data the LSET in flight carries: a newer update made meanwhile is sent after it.
    pub lset_sent: Option<Vec<u8>>,
    /// The NEW of a joiner's reply queue, sent beside the LGET of the address it joins, waits for its answer.
    pub reply_in_flight: bool,
    /// The address link failed while that NEW was out: the queue it makes is deleted.
    pub drop_reply: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SubState {
    /// Subscribed on the current session of the receive queue's server.
    pub subscribed: bool,
    pub in_flight: bool,
    /// Wall-clock ms at which `on_tick` sends the SUB again (0: only on the next `Up`). Set when
    /// a SUB failed while its session stayed up, or after an `END` this client answers with a
    /// new SUB: without it the queue stays unsubscribed until the session drops, and nothing
    /// reaches this client meanwhile.
    pub retry_at: i64,
    /// The SUBs that failed in a row since the last one answered, for the back-off.
    pub failures: u32,
    /// When the queue's recent `END`s came, wall-clock ms (at most [`END_LIMIT`]), for the cap
    /// on subscribing again after one.
    pub ends: Vec<i64>,
}

/// `END`s within [`END_WINDOW_MS`] that this client answers with a new SUB at once; the next one
/// means another client really holds the queue, and it is left to it for [`END_WINDOW_MS`] (or
/// until the next session).
pub(crate) const END_LIMIT: usize = 3;
pub(crate) const END_WINDOW_MS: i64 = 10 * 60 * 1000;

pub(crate) struct Conn {
    pub rec: ConnRecord,
    pub ratchet: Option<Ratchet>,
    /// Ids of the stored pending sends, oldest first. Eviction: an id leaves when its message is sent, dropped or expired.
    pub sends: VecDeque<AgentMsgId>,
    pub send: SendState,
    pub step: StepState,
    pub sub: SubState,
    /// When it was deleted while sends still waited: it goes once they are delivered.
    pub deleting: Option<i64>,
    /// `EREADY`s sent to bring the KEM back after a re-sync (`resync/pq_nudge.rs`).
    pub pq_nudges: u8,
}

impl Conn {
    pub(crate) fn new(rec: ConnRecord, ratchet: Option<Ratchet>) -> Self {
        Self {
            rec,
            ratchet,
            sends: VecDeque::new(),
            send: SendState::default(),
            step: StepState::default(),
            sub: SubState::default(),
            deleting: None,
            pq_nudges: 0,
        }
    }
}
