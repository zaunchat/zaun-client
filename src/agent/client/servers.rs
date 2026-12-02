//! One SMP connection per server, opened when a queue first needs it and closed when no connection uses the server.
use std::collections::HashMap;
use std::sync::Arc;

use crossbeam_channel::Sender;

use crate::smp::{
    Clock, ConnConfig, Connector, Request, SmpConnection, SmpError, SmpEvent, SmpEventKind,
    SmpServer,
};

pub(crate) struct Servers {
    /// Eviction: `retain` closes the servers no stored queue names.
    slots: HashMap<SmpServer, SmpConnection>,
    connector: Arc<dyn Connector>,
    clock: Arc<dyn Clock>,
    cfg: ConnConfig,
    events: Sender<SmpEvent>,
    /// While corked, commands wait here and `flush` hands each server's over as one batch, so the
    /// commands of one engine turn share a block. Eviction: emptied by every `flush`.
    corked: Option<Vec<(SmpServer, Request, u64)>>,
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
            corked: None,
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
        self.ensure(server)?;
        let Some(c) = self.slots.get(server) else {
            return Err(SmpError::Closed);
        };
        match self.corked.as_mut() {
            // The same refusals as `send_tagged`, so that the caller retries as it would.
            Some(held) if c.is_up() => {
                held.push((server.clone(), request, tag));
                Ok(())
            }
            Some(_) => Err(SmpError::NotConnected),
            None => c.send_tagged(request, tag),
        }
    }

    /// Holds commands until `flush`.
    pub(crate) fn cork(&mut self) {
        self.corked.get_or_insert_with(Vec::new);
    }

    /// Sends what was held, one batch per server in the order queued. A batch the connection no
    /// longer takes is answered with the error, as a refused `send_tagged` would have been later.
    pub(crate) fn flush(&mut self) {
        let Some(held) = self.corked.take() else {
            return;
        };
        let mut by_server: Vec<(SmpServer, Vec<(Request, u64)>)> = Vec::new();
        for (server, request, tag) in held {
            match by_server.iter_mut().find(|(s, _)| *s == server) {
                Some((_, list)) => list.push((request, tag)),
                None => by_server.push((server, vec![(request, tag)])),
            }
        }
        for (server, list) in by_server {
            let tags: Vec<u64> = list.iter().map(|(_, t)| *t).collect();
            let mut list = list.into_iter();
            let Some(first) = list.next() else { continue };
            let sent = match self.slots.get(&server) {
                Some(c) => c.send_tagged_batch(first, list.collect()),
                None => Err(SmpError::Closed),
            };
            if let Err(e) = sent {
                let server = Arc::new(server);
                for tag in tags {
                    let _ = self.events.send(SmpEvent {
                        server: Arc::clone(&server),
                        kind: SmpEventKind::Reply {
                            tag,
                            answer: Err(e.clone()),
                        },
                    });
                }
            }
        }
    }

    /// Closes every server `keep` says no queue uses any more.
    pub(crate) fn retain(&mut self, keep: impl Fn(&SmpServer) -> bool) {
        let gone: Vec<SmpServer> = self.slots.keys().filter(|s| !keep(s)).cloned().collect();
        for srv in gone {
            if let Some(conn) = self.slots.remove(&srv) {
                // `close` joins the connection thread, which may be inside a TCP connect for up to
                // `connect_timeout`; the engine thread must not wait for that.
                let spawned = std::thread::Builder::new()
                    .name("smp-close".into())
                    .spawn(move || conn.close());
                drop(spawned); // without a thread the closure is dropped, which closes the connection here
            }
        }
    }

    /// Waits for every connection thread; for shutdown, not for the engine loop.
    pub(crate) fn close_all(&mut self) {
        for c in self.slots.values() {
            c.close();
        }
        self.slots.clear();
    }
}
