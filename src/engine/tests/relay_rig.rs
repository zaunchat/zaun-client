//! Two engines with the real agent on the in-memory relay, run as the client runs them, for the tests of what a turn sends and when.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::Dir;
use crate::agent::client::{AgentClient, SystemWallClock};
use crate::agent::testing::{FakeConnector, FakeSmp};
use crate::engine::durable::Durable;
use crate::engine::log::Log;
use crate::engine::{Engine, NativeAgent, SystemClock};
use crate::store::Store;
use crate::types::model::ChatRef;
use crate::types::{Event, Request};

const WAIT: Duration = Duration::from_secs(10);

pub struct Side {
    pub requests: Sender<Request>,
    pub events: Receiver<Event>,
    pub thread: JoinHandle<()>,
}

/// An engine named `name` on `smp`, run as the client runs it; while `fail` is on, its store's
/// commits fail. With `durable`, its commands wait for that sync (`durable.rs`).
pub fn side(
    dir: &Dir,
    name: &str,
    smp: &Arc<FakeSmp>,
    fail: Arc<AtomicBool>,
    durable: Option<Durable>,
) -> Side {
    let mut config = dir.hello(name);
    config.dir = dir.0.join(name);
    config.relays = vec![smp.address().to_string()];
    let smp = Arc::clone(smp);
    let (requests, requests_rx) = unbounded();
    let (events_tx, events) = unbounded();
    let thread = std::thread::spawn(move || {
        std::fs::create_dir_all(&config.dir).unwrap();
        let path = config.dir.join("chat.db");
        let store = Store::open_with_commit_switch(&path, super::KEY, fail).unwrap();
        let (tx, rx) = unbounded();
        let agent = NativeAgent::with_client(&config.relays, Log::discard(), |cfg| {
            AgentClient::with_parts(
                cfg,
                tx,
                Arc::new(FakeConnector(smp)),
                Arc::new(crate::smp::SystemClock::new()),
                Arc::new(SystemWallClock),
            )
        })
        .without_relay_tests();
        let mut engine = Engine::new(store, agent, Box::new(SystemClock), Log::discard());
        engine.start(&config).unwrap();
        engine.durable = durable;
        crate::engine::run::run(engine, &requests_rx, rx, &events_tx);
    });
    Side {
        requests,
        events,
        thread,
    }
}

/// The first event `pick` takes from `side`; each event comes within `WAIT`.
pub fn wait_for<T>(side: &Side, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    loop {
        let e = side.events.recv_timeout(WAIT).expect("the awaited event");
        if let Some(t) = pick(e) {
            return t;
        }
    }
}

/// The id of a friend ready to chat, from a chat list `side` puts out.
pub fn ready_friend(side: &Side) -> i64 {
    wait_for(side, |e| match e {
        Event::Chats { friends, .. } => friends.iter().find(|f| f.ready).map(|f| f.id),
        _ => None,
    })
}

/// The relay's SEND count once it has stopped changing for a while.
pub fn settled_sends(smp: &FakeSmp) -> usize {
    let mut last = smp.count("SEND");
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = smp.count("SEND");
        if now == last {
            return now;
        }
        last = now;
    }
}

/// Alice (with `durable`) and Bob on `smp`, friends: Alice's id for Bob and Bob's for Alice.
pub fn friends(
    dir: &Dir,
    smp: &Arc<FakeSmp>,
    fail: Arc<AtomicBool>,
    durable: Option<Durable>,
) -> (Side, Side, i64, i64) {
    let alice = side(dir, "alice", smp, fail, durable);
    let bob = side(dir, "bob", smp, Arc::new(AtomicBool::new(false)), None);
    alice.requests.send(Request::CreateInvite).unwrap();
    let link = wait_for(&alice, |e| match e {
        Event::Invite(link) => Some(link),
        _ => None,
    });
    bob.requests.send(Request::Connect(link)).unwrap();
    let (to_bob, to_alice) = (ready_friend(&alice), ready_friend(&bob));
    (alice, bob, to_bob, to_alice)
}

/// A text to `chat`.
pub fn text(chat: i64, text: &str) -> Request {
    Request::Send {
        chat: ChatRef::Direct(chat),
        text: text.into(),
        reply_to: None,
        mentions: Vec::new(),
    }
}
