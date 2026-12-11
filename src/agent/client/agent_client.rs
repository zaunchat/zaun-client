//! The agent's state, owned by the engine thread, and the plumbing every flow uses: emit, request, save.
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(feature = "native")]
use crossbeam_channel::Sender;

use crate::smp::{Clock, Request, SmpServer};
#[cfg(feature = "native")]
use crate::smp::{Connector, SmpEvent, SystemClock, TlsConnector};

#[cfg(feature = "native")]
use super::clock::SystemWallClock;
use super::clock::WallClock;
use super::config::{AgentConfig, ms};
use super::conn::Conn;
use super::event::AgentEvent;
use super::ids::ConnId;
use super::ops::{Op, OpKind, Ops};
use super::servers::Servers;
use crate::agent::error::{AgentError, Result};
use crate::agent::proxy::Proxies;

pub struct AgentClient {
    pub(crate) cfg: AgentConfig,
    pub(crate) clock: Arc<dyn WallClock>,
    pub(crate) servers: Servers,
    pub(crate) ops: Ops,
    pub(crate) proxies: Proxies,
    /// Every stored connection is loaded. Eviction: an entry leaves on `delete`.
    pub(crate) conns: HashMap<ConnId, Conn>,
    /// Receive queue id to its connection; follows `conns`.
    pub(crate) by_rcv: HashMap<Vec<u8>, ConnId>,
    /// Eviction: emptied by `drain_events`, which the engine calls after each call into the agent.
    pub(crate) events: Vec<AgentEvent>,
    /// The receive queue of a connection deleted while its NEW was out, to DEL once the NEW is
    /// answered. Eviction: an entry leaves with that answer (every tagged command gets one), or on `close`.
    pub(crate) orphans: HashMap<ConnId, crate::agent::records::RcvQueue>,
    /// Requests on an address whose ACK waits for the answer (address, request number) to the
    /// SMP message id and the wall-clock ms by which it goes anyway (`request_in.rs`).
    /// Eviction: an entry leaves on accept, reject, that deadline, or `close`.
    pub(crate) held_requests: HashMap<(ConnId, i64), (Vec<u8>, i64)>,
    /// Relays drawn ahead per operator for the next queue (`choice.rs`). Eviction: an entry
    /// leaves when one of its relays is used, or leaves the configuration.
    pub(crate) drawn: HashMap<Option<u8>, Vec<SmpServer>>,
    /// SENDs in flight behind another of their connection (`delivery/worker.rs`), at most
    /// `PIPELINED_MAX`; each answer of one takes it off.
    pub(crate) pipelined: usize,
    /// Tests stop a queue rotation between its stored steps, to restart there.
    #[cfg(test)]
    pub(crate) hold_switch: bool,
    /// Tests play an agent from before `resync/pq_nudge.rs`.
    #[cfg(test)]
    pub(crate) no_pq_nudges: bool,
}

impl AgentClient {
    /// Connects over TCP and TLS. SMP events arrive on the receiver of `smp_events`; pass each to `on_smp`.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn new(cfg: AgentConfig, smp_events: Sender<SmpEvent>) -> Self {
        Self::with_parts(
            cfg,
            smp_events,
            Arc::new(TlsConnector),
            Arc::new(SystemClock::new()),
            Arc::new(SystemWallClock),
        )
    }

    /// With a given transport and clocks, for tests.
    #[cfg(feature = "native")]
    #[must_use]
    pub fn with_parts(
        cfg: AgentConfig,
        smp_events: Sender<SmpEvent>,
        connector: Arc<dyn Connector>,
        smp_clock: Arc<dyn Clock>,
        clock: Arc<dyn WallClock>,
    ) -> Self {
        let servers = Servers::new(cfg.smp.clone(), connector, smp_clock, smp_events);
        Self::with_servers(cfg, servers, clock)
    }

    /// Reaches relays through `pool`, whose owner feeds it the tunnel's bytes; SMP events
    /// arrive on the channel the pool was given.
    #[cfg(not(feature = "native"))]
    #[must_use]
    pub fn with_pool(
        cfg: AgentConfig,
        pool: crate::smp::SharedPool,
        smp_clock: Arc<dyn Clock>,
        clock: Arc<dyn WallClock>,
    ) -> Self {
        Self::with_servers(cfg, Servers::new(pool, smp_clock), clock)
    }

    fn with_servers(cfg: AgentConfig, servers: Servers, clock: Arc<dyn WallClock>) -> Self {
        Self {
            cfg,
            clock,
            servers,
            ops: Ops::default(),
            proxies: Proxies::default(),
            conns: HashMap::new(),
            by_rcv: HashMap::new(),
            events: Vec::new(),
            orphans: HashMap::new(),
            held_requests: HashMap::new(),
            pipelined: 0,
            drawn: HashMap::new(),
            #[cfg(test)]
            hold_switch: false,
            #[cfg(test)]
            no_pq_nudges: false,
        }
    }

    /// The events since the last call, in order.
    pub fn drain_events(&mut self) -> Vec<AgentEvent> {
        std::mem::take(&mut self.events)
    }

    /// The earliest wall-clock ms at which `on_tick` has work: a retry or a handshake step.
    #[must_use]
    pub fn next_wake(&self) -> Option<i64> {
        self.conns
            .values()
            .flat_map(|c| {
                let send =
                    (!c.sends.is_empty() && c.send.in_flight.is_empty()).then_some(c.send.next_at);
                let waiting = c.step.retry_at > 0 && c.step.retry_at < i64::MAX;
                let step = (!c.step.in_flight && waiting).then_some(c.step.retry_at);
                let sub = (!c.sub.subscribed && !c.sub.in_flight && c.sub.retry_at > 0)
                    .then_some(c.sub.retry_at);
                [send, step, sub]
            })
            .flatten()
            .chain(self.held_requests.values().map(|(_, at)| *at))
            .min()
    }

    /// Holds the commands sent from here until `flush`, which writes each server's in one batch.
    pub fn cork(&mut self) {
        #[cfg(feature = "native")]
        self.servers.cork();
    }

    /// Sends what `cork` held.
    pub fn flush(&mut self) {
        #[cfg(feature = "native")]
        self.servers.flush();
    }

    /// Moves what `cork` held aside as turn `turn`'s, until `release` sends it.
    pub fn seal(&mut self, turn: u64) {
        #[cfg(feature = "native")]
        self.servers.seal(turn);
        #[cfg(not(feature = "native"))]
        let _ = turn;
    }

    /// Sends what `seal` set aside for every turn up to `upto`, in order.
    pub fn release(&mut self, upto: u64) {
        #[cfg(feature = "native")]
        self.servers.release(upto);
        #[cfg(not(feature = "native"))]
        let _ = upto;
    }

    /// Drops what `cork` held and `seal` set aside, unsent.
    pub fn discard(&mut self) {
        #[cfg(feature = "native")]
        self.servers.discard();
    }

    /// The network changed: every SMP connection dials again now (`reconnectAllServers`).
    pub fn reconnect_all(&self) {
        self.servers.reconnect_all();
    }

    /// Closes every SMP connection; the state stays in the store.
    pub fn close(&mut self) {
        self.servers.close_all();
        self.ops.forget_server(|_| false);
        // The answers of the forgotten SENDs never come: none is in flight any more.
        for c in self.conns.values_mut() {
            c.send.in_flight.clear();
        }
        self.pipelined = 0;
        self.orphans.clear();
        self.held_requests.clear();
        self.proxies.clear();
    }

    pub(crate) fn now(&self) -> i64 {
        self.clock.now_ms()
    }

    pub(crate) fn emit(&mut self, e: AgentEvent) {
        self.events.push(e);
    }

    pub(crate) fn conn(&self, id: ConnId) -> Result<&Conn> {
        self.conns.get(&id).ok_or(AgentError::ConnNotFound)
    }

    pub(crate) fn conn_mut(&mut self, id: ConnId) -> Result<&mut Conn> {
        self.conns.get_mut(&id).ok_or(AgentError::ConnNotFound)
    }

    pub(crate) fn step_retry_after(&self) -> i64 {
        self.now() + ms(self.cfg.step_retry)
    }

    /// Sends `request` tagged; false when it could not even be queued (the server is down or busy).
    pub(crate) fn request(
        &mut self,
        conn: ConnId,
        kind: OpKind,
        server: &SmpServer,
        request: Request,
    ) -> bool {
        self.request_on(conn, kind, server, request, None).is_some()
    }

    /// [`AgentClient::request`] on the connection `lane` names (`Servers::send_on`): which
    /// one it went on, or `None` when it did not go.
    pub(crate) fn request_on(
        &mut self,
        conn: ConnId,
        kind: OpKind,
        server: &SmpServer,
        request: Request,
        lane: Option<bool>,
    ) -> Option<bool> {
        let tag = self.ops.next_tag();
        let went = self.servers.send_on(server, request, tag, lane).ok()?;
        let server = server.clone();
        self.ops.insert(tag, Op { conn, kind, server });
        Some(went)
    }
}
