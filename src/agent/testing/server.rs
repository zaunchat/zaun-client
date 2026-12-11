//! An in-memory SMP server for the agent tests: queues, subscriptions and checked command authorisation, over plain blocks.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crossbeam_channel::Sender;

use super::connector::write;
use super::queues::{Queues, deliver};
use crate::crypto::{Alg, KeyPair, random_vec};
use crate::smp::SmpServer;
use crate::smp::testing::{Identity, identity};

pub struct Session {
    pub tx: Sender<Vec<u8>>,
    pub closed: Arc<AtomicBool>,
    pub session_id: Vec<u8>,
}

/// An answer to a SEND held back: session, corr id, entity, answer.
pub type HeldAnswer = (u64, Vec<u8>, Vec<u8>, crate::smp::Response);

pub struct Inner {
    pub queues: Queues,
    pub sessions: HashMap<u64, Session>,
    pub next_session: u64,
    pub refuse: bool,
    pub server_key: KeyPair,
    /// Command names in arrival order, for assertions.
    pub log: Vec<&'static str>,
    /// Connections clients opened to this server.
    pub connects: usize,
    /// As a proxy: the destination of each session PRXY opened, by session id. Eviction: none, a test's lifetime.
    pub relayed: HashMap<Vec<u8>, Arc<FakeSmp>>,
    /// As a destination: the sessions proxies opened here. Eviction: none, a test's lifetime.
    pub proxy_sessions: HashSet<Vec<u8>>,
    /// As a destination: the commands that came forwarded by a proxy, in order.
    pub forwarded: Vec<String>,
    /// As a destination: refuse proxies as a relay without forwarding support would.
    pub no_forwarding: bool,
    /// SUBs to drop unanswered and without subscribing, as a relay too slow to answer in time.
    pub lose_subs: usize,
    /// The command being handled was dropped: its answer goes nowhere.
    pub lost: bool,
    /// While set, the answers to SENDs wait here (session, corr id, entity, answer) until
    /// [`FakeSmp::release_sends`]: a relay far away. Eviction: emptied by that call.
    pub held_sends: Option<Vec<HeldAnswer>>,
}

pub struct FakeSmp {
    pub version: u16,
    pub inner: Mutex<Inner>,
    pub identity: Identity,
    pub host: String,
    /// The servers this one reaches as a proxy.
    pub net: Mutex<Vec<Arc<FakeSmp>>>,
}

impl FakeSmp {
    pub fn new() -> Arc<Self> {
        Self::at("fake.test")
    }

    /// A server whose address is `host` and the key hash of its own identity, as PKEY is checked against.
    pub fn at(host: &str) -> Arc<Self> {
        Arc::new(Self {
            identity: identity(),
            host: host.to_owned(),
            net: Mutex::new(Vec::new()),
            version: 23,
            inner: Mutex::new(Inner {
                queues: Queues {
                    quota: 128,
                    ..Queues::default()
                },
                sessions: HashMap::new(),
                next_session: 0,
                refuse: false,
                server_key: KeyPair::generate(Alg::X25519).unwrap(),
                log: Vec::new(),
                connects: 0,
                relayed: HashMap::new(),
                proxy_sessions: HashSet::new(),
                forwarded: Vec::new(),
                no_forwarding: false,
                lose_subs: 0,
                lost: false,
                held_sends: None,
            }),
        })
    }

    pub fn address(&self) -> SmpServer {
        let hash = crate::encoding::b64_encode(&self.identity.key_hash, true);
        format!("smp://{hash}@{}", self.host).parse().unwrap()
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// Cuts every connection, as a network failure would; with `refuse`, new ones fail until `refuse(false)`.
    pub fn drop_links(&self) {
        let mut i = self.lock();
        let ids: Vec<u64> = i.sessions.keys().copied().collect();
        for id in ids {
            i.end_session(id);
        }
    }

    pub fn refuse(&self, on: bool) {
        self.lock().refuse = on;
    }

    /// Holds the answers to SENDs from now until [`FakeSmp::release_sends`].
    pub fn hold_sends(&self) {
        self.lock().held_sends = Some(Vec::new());
    }

    /// Sends the held answers, each with `answer` in place of its own when given, in order,
    /// and stops holding.
    pub fn release_sends(&self, answer: impl Fn(usize) -> Option<crate::smp::Response>) {
        let mut i = self.lock();
        let held = i.held_sends.take().unwrap_or_default();
        for (n, (s, corr, entity, r)) in held.into_iter().enumerate() {
            if let Some(tx) = i.sessions.get(&s).map(|x| x.tx.clone()) {
                write(&tx, self.version, &corr, &entity, &answer(n).unwrap_or(r));
            }
        }
    }

    /// The SENDs whose answers are held.
    pub fn held_sends(&self) -> usize {
        self.lock().held_sends.as_ref().map_or(0, Vec::len)
    }

    pub fn count(&self, name: &str) -> usize {
        self.lock().log.iter().filter(|n| **n == name).count()
    }

    /// A SUB for `rcv_id` from a connection the client no longer reads, run now: a relay that
    /// read it late from a socket the client gave up on during an outage. The queue's
    /// subscriber hears END, and the queue is subscribed to that dead connection.
    pub fn take_over(&self, rcv_id: &[u8]) {
        let mut i = self.lock();
        let Some(q) = i.queues.by_rcv.get_mut(rcv_id) else {
            return;
        };
        let old = q.subscriber.replace(GONE);
        q.delivered = None;
        if let Some(tx) = old.and_then(|s| i.sessions.get(&s)).map(|x| x.tx.clone()) {
            write(&tx, self.version, &[], rcv_id, &crate::smp::Response::End);
        }
    }

    /// What a hostile relay can do: put `body` on queue `rcv_id` without any SEND.
    pub fn inject(&self, rcv_id: &[u8], body: Vec<u8>) {
        let mut i = self.lock();
        let mut pushes = Vec::new();
        if let Some(q) = i.queues.by_rcv.get_mut(rcv_id) {
            q.msgs.push_back((random_vec(24).unwrap(), Some(body)));
            deliver(q, &mut pushes);
        }
        for (s, e, r) in pushes {
            if let Some(tx) = i.sessions.get(&s).map(|x| x.tx.clone()) {
                write(&tx, self.version, &[], &e, &r);
            }
        }
    }
}

/// A session id no client holds: what it is sent goes nowhere.
pub const GONE: u64 = u64::MAX;

impl Inner {
    pub fn end_session(&mut self, id: u64) {
        if let Some(s) = self.sessions.remove(&id) {
            s.closed.store(true, Ordering::Release);
        }
        for q in self.queues.by_rcv.values_mut() {
            if q.subscriber == Some(id) {
                q.subscriber = None;
                q.delivered = None;
            }
        }
    }
}
