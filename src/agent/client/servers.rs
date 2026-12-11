//! One SMP connection per server, opened when a queue first needs it and closed when no connection uses the server; and beside it, once this client sends there, one for its SENDs.
//!
//! A relay writes each answer as it is ready, without `TCP_NODELAY`, so a small answer written while an earlier one on the same connection is unacknowledged waits a round trip. With SENDs and their OKs on a connection of their own, a message delivered to this client (MSG) or the OK of its ACK never waits behind a SEND's OK, nor the other way round. A SEND uses that connection only while it is up, else the main one; a queue's messages go together only on one connection (`send_on`), so switching cannot reorder them.
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crossbeam_channel::Sender;

use crate::smp::{
    Clock, ConnConfig, Connector, Request, SmpConnection, SmpError, SmpEvent, SmpEventKind,
    SmpServer,
};

/// A command waiting to go: its server, whether on the SEND connection, and its reply tag.
pub(super) type Held = (SmpServer, bool, Request, u64);

pub(crate) struct Servers {
    /// Eviction: `retain` closes the servers no stored queue names.
    slots: HashMap<SmpServer, SmpConnection>,
    connector: Arc<dyn Connector>,
    clock: Arc<dyn Clock>,
    cfg: ConnConfig,
    pub(super) events: Sender<SmpEvent>,
    /// The SEND connection to each server this client sent to. Its answers reach `events`; its
    /// `Up`, `Down` and failed connects do not, since subscriptions live on the main one.
    /// Eviction: as `slots`.
    send_slots: HashMap<SmpServer, SmpConnection>,
    /// While corked, commands wait here and `flush` hands each server's over as one batch, so the
    /// commands of one engine turn share a block. Eviction: emptied by every `flush`.
    pub(super) corked: Option<Vec<Held>>,
    /// Committed turns' commands, by turn, until a sync of the store's log covers the commit
    /// (`sealed.rs`). Eviction: `release` sends them in order and `discard` drops them; the
    /// engine stops taking work while too many turns wait (`engine::durable::MAX_WAITING`).
    pub(super) sealed: VecDeque<(u64, Vec<Held>)>,
}

impl Servers {
    pub(crate) fn new(
        cfg: ConnConfig,
        connector: Arc<dyn Connector>,
        clock: Arc<dyn Clock>,
        events: Sender<SmpEvent>,
    ) -> Self {
        Self {
            slots: HashMap::new(),
            connector,
            clock,
            cfg,
            events,
            send_slots: HashMap::new(),
            corked: None,
            sealed: VecDeque::new(),
        }
    }

    /// Whether `request` goes on the SEND connection: a SEND while that connection is up. The
    /// first SEND to a server opens it, and goes on the main connection meanwhile.
    fn on_send_lane(&mut self, server: &SmpServer, request: &Request) -> bool {
        if !matches!(request.command, crate::smp::Command::Send { .. }) {
            return false;
        }
        if let Some(c) = self.send_slots.get(server) {
            return c.is_up();
        }
        let (tx, rx) = crossbeam_channel::unbounded::<SmpEvent>();
        let opened = SmpConnection::open_with(
            server.clone(),
            self.cfg.clone(),
            Arc::clone(&self.connector),
            Arc::clone(&self.clock),
            tx,
        );
        if let Ok(conn) = opened {
            let events = self.events.clone();
            // Ends when the connection is closed and drops its sender.
            let spawned = std::thread::Builder::new()
                .name("smp-send-events".into())
                .spawn(move || {
                    for ev in rx {
                        let pass = !matches!(
                            ev.kind,
                            SmpEventKind::Up(_)
                                | SmpEventKind::Down(_)
                                | SmpEventKind::ConnectFailed(_)
                        );
                        if pass && events.send(ev).is_err() {
                            return;
                        }
                    }
                });
            if spawned.is_ok() {
                self.send_slots.insert(server.clone(), conn);
            } else {
                conn.close();
            }
        }
        false
    }

    pub(super) fn lane(&self, server: &SmpServer, send_lane: bool) -> Option<&SmpConnection> {
        if send_lane {
            self.send_slots.get(server)
        } else {
            self.slots.get(server)
        }
    }

    /// Opens the connection if there is none; it reports `Up` on the event channel.
    pub(crate) fn ensure(&mut self, server: &SmpServer) -> Result<(), SmpError> {
        if self.slots.contains_key(server) {
            return Ok(());
        }
        let conn = SmpConnection::open_with(
            server.clone(),
            self.cfg.clone(),
            Arc::clone(&self.connector),
            Arc::clone(&self.clock),
            self.events.clone(),
        )?;
        self.slots.insert(server.clone(), conn);
        Ok(())
    }

    pub(crate) fn send(
        &mut self,
        server: &SmpServer,
        request: Request,
        tag: u64,
    ) -> Result<(), SmpError> {
        self.send_on(server, request, tag, None).map(drop)
    }

    /// [`Servers::send`] on the connection `lane` names (the SEND one when `true`), refused
    /// with `Busy` when the request would take the other: a SEND that goes while another of
    /// its queue waits for its answer must take the same connection, or it could overtake it.
    /// Returns whether it went on the SEND connection.
    pub(crate) fn send_on(
        &mut self,
        server: &SmpServer,
        request: Request,
        tag: u64,
        lane: Option<bool>,
    ) -> Result<bool, SmpError> {
        self.ensure(server)?;
        let send_lane = self.on_send_lane(server, &request);
        if lane.is_some_and(|l| l != send_lane) {
            return Err(SmpError::Busy);
        }
        let up = match self.lane(server, send_lane) {
            Some(c) => c.is_up(),
            None => return Err(SmpError::Closed),
        };
        match self.corked.as_mut() {
            // The same refusals as `send_tagged`, so that the caller retries as it would.
            Some(held) if up => {
                held.push((server.clone(), send_lane, request, tag));
                Ok(send_lane)
            }
            Some(_) => Err(SmpError::NotConnected),
            None => match self.lane(server, send_lane) {
                Some(c) => c.send_tagged(request, tag).map(|()| send_lane),
                None => Err(SmpError::Closed),
            },
        }
    }

    /// Holds commands until `flush`.
    pub(crate) fn cork(&mut self) {
        self.corked.get_or_insert_with(Vec::new);
    }

    /// Drops what was held and sealed; the engine stops after this, so nobody waits for the
    /// answers.
    pub(crate) fn discard(&mut self) {
        self.corked = None;
        self.sealed.clear();
    }

    /// Sends what was held, one batch per server in the order queued.
    pub(crate) fn flush(&mut self) {
        if let Some(held) = self.corked.take() {
            self.send_held(held);
        }
    }

    /// Closes every server `keep` says no queue uses any more.
    pub(crate) fn retain(&mut self, keep: impl Fn(&SmpServer) -> bool) {
        let gone: Vec<SmpServer> = self.slots.keys().filter(|s| !keep(s)).cloned().collect();
        let gone_send: Vec<SmpServer> = self
            .send_slots
            .keys()
            .filter(|s| !keep(s))
            .cloned()
            .collect();
        let closing = gone
            .iter()
            .filter_map(|s| self.slots.remove(s))
            .chain(gone_send.iter().filter_map(|s| self.send_slots.remove(s)))
            .collect::<Vec<_>>();
        for conn in closing {
            // `close` joins the connection thread, which may be inside a TCP connect for up to
            // `connect_timeout`; the engine thread must not wait for that.
            let spawned = std::thread::Builder::new()
                .name("smp-close".into())
                .spawn(move || conn.close());
            drop(spawned); // without a thread the closure is dropped, which closes the connection here
        }
    }

    /// The network changed: every connection dials again now.
    pub(crate) fn reconnect_all(&self) {
        for c in self.slots.values().chain(self.send_slots.values()) {
            c.reconnect_now();
        }
    }

    /// Waits for every connection thread; for shutdown, not for the engine loop.
    pub(crate) fn close_all(&mut self) {
        for c in self.slots.values().chain(self.send_slots.values()) {
            c.close();
        }
        self.slots.clear();
        self.send_slots.clear();
    }
}
