//! A committed turn's commands, held until a sync of the store's log covers its commit (`engine/durable.rs`), then sent in the order queued.
use std::sync::Arc;

use super::servers::{Held, Servers};
use crate::smp::{Request, SmpError, SmpEvent, SmpEventKind, SmpServer};

/// A server and whether it is its SEND connection.
type Lane = (SmpServer, bool);

impl Servers {
    /// Moves the turn's held commands aside as turn `turn`'s, to wait for `release`.
    pub(crate) fn seal(&mut self, turn: u64) {
        if let Some(held) = self.corked.take().filter(|h| !h.is_empty()) {
            self.sealed.push_back((turn, held));
        }
    }

    /// Sends the commands of every sealed turn up to `upto`, oldest first.
    pub(crate) fn release(&mut self, upto: u64) {
        let mut out = Vec::new();
        while self.sealed.front().is_some_and(|(t, _)| *t <= upto) {
            if let Some((_, held)) = self.sealed.pop_front() {
                out.extend(held);
            }
        }
        self.send_held(out);
    }

    /// Sends what was held, one batch per server in the order queued. A batch the connection no
    /// longer takes is answered with the error, as a refused `send_tagged` would have been later.
    pub(super) fn send_held(&mut self, held: Vec<Held>) {
        let mut by_server: Vec<(Lane, Vec<(Request, u64)>)> = Vec::new();
        for (server, lane, request, tag) in held {
            let key = (server, lane);
            match by_server.iter_mut().find(|(k, _)| *k == key) {
                Some((_, list)) => list.push((request, tag)),
                None => by_server.push((key, vec![(request, tag)])),
            }
        }
        for ((server, lane), list) in by_server {
            let tags: Vec<u64> = list.iter().map(|(_, t)| *t).collect();
            let mut list = list.into_iter();
            let Some(first) = list.next() else { continue };
            let sent = match self.lane(&server, lane) {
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
}
