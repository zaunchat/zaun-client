//! The engine, its agent's tunnel pool and the channels between them, opened from the start options.
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crossbeam_channel::Receiver;

use super::clock::JsClock;
use super::console::Console;
use super::files::Files;
use super::options::{Options, Transport};
use super::outcome::Outcome;
use super::shared::Shared;
use super::socket::WsDialer;
use super::tcp::TcpDialer;
use super::waiters::Waiters;
use crate::agent::client::AgentClient;
use crate::engine::jobs::JobDone;
use crate::engine::log::Log;
use crate::engine::machine::{IDLE, MIN_SLEEP};
use crate::engine::{AgentPort, Clock, Engine, NativeAgent};
use crate::roster::Roster;
use crate::smp::{self, ConnConfig, Dialer, SharedPool, SmpEvent, SystemClock, TunnelPool};
use crate::store::{Store, StoreError};
use crate::types::Config;
use crate::types::model::ChatProfile;

pub(super) struct Core {
    pub(super) engine: Engine<NativeAgent>,
    pub(super) pool: SharedPool,
    pub(super) smp: Receiver<SmpEvent>,
    pub(super) jobs: Receiver<JobDone>,
    pub(super) smp_clock: Arc<dyn smp::Clock>,
    pub(super) waiters: Waiters,
    pub(super) files: Files,
    pub(super) roster: Roster,
    /// The user's profile as the engine last said, for `user` and `setName`.
    pub(super) profile: Option<ChatProfile>,
    pub(super) log: Log,
    pub(super) timeout_ms: i64,
    /// Wall ms at which the engine's own timers are next due.
    pub(super) engine_due: i64,
    /// The store revision JS last heard of through `change`.
    pub(super) seen_rev: u64,
    pub(super) next_tag: u64,
    /// A Rust layer listens: what it hears is collected too.
    pub(super) layered: bool,
}

impl Core {
    pub(super) fn open(o: &Options, shared: &Rc<Shared>) -> Result<Core, StoreError> {
        let store = match &o.snapshot {
            Some(bytes) => Store::open_snapshot_with_changes(bytes, &o.changes, &o.key)?,
            None => Store::open_memory(&o.key)?,
        };
        let log = if o.log {
            Log::new(Console::default())
        } else {
            Log::discard()
        };
        let (tx, smp) = crossbeam_channel::unbounded();
        let shared = Rc::downgrade(shared);
        let files_shared = std::rc::Weak::clone(&shared);
        let dialer: Box<dyn Dialer> = match &o.transport {
            Transport::Tunnel(url) => Box::new(WsDialer {
                url: url.clone(),
                shared,
            }),
            Transport::Tcp => Box::new(TcpDialer { shared }),
        };
        let mut conn = ConnConfig::default();
        o.relay.apply(&mut conn);
        let pool = TunnelPool::new(conn, o.token.clone(), dialer, tx);
        let pool: SharedPool = Rc::new(RefCell::new(pool));
        let smp_clock: Arc<dyn smp::Clock> = Arc::new(SystemClock::new());
        let agent = NativeAgent::with_client_timed(&o.relays, log.clone(), o.relay, |cfg| {
            let clock = Arc::clone(&smp_clock);
            AgentClient::with_pool(cfg, Rc::clone(&pool), clock, Arc::new(JsClock))
        });
        let mut engine = Engine::new(store, agent, Box::new(JsClock), log.clone());
        let config = Config {
            dir: PathBuf::new(),
            // The engine does not need it; the store is already open.
            key: zeroize::Zeroizing::new(String::new()),
            name: o.name.clone(),
            relays: o.relays.clone(),
            proxy_mode: o.proxy_mode,
            proxy_fallback: o.proxy_fallback,
            data_tags: o.data_tags.clone(),
            roster_deltas: o.roster_deltas,
            keep_received_texts: true,
            received_texts_per_contact: None,
        };
        let files = Files::attach(&mut engine, &o.transport, o.token.clone(), files_shared);
        engine.start(&config)?;
        // `Ready` only reaches JS on the first flush, after `start` has resolved; `user` must
        // already answer then.
        let profile = Some(engine.state.user.to_wire());
        let jobs = engine.job_results();
        let mut roster = Roster::default();
        roster.deltas = o.roster_deltas;
        Ok(Core {
            engine,
            pool,
            smp,
            jobs,
            smp_clock,
            waiters: Waiters::default(),
            files,
            roster,
            profile,
            log,
            timeout_ms: o.timeout_ms,
            engine_due: 0,
            seen_rev: 0,
            next_tag: 0,
            layered: false,
        })
    }

    /// How long the timer may wait: the engine's timers, the sessions', the waiting calls'.
    pub(super) fn wait_ms(&self) -> u64 {
        let wall = JsClock.wall_ms();
        let smp_now = self.smp_clock.now_ms();
        let pool = self.pool.try_borrow().ok().and_then(|p| p.next_deadline());
        let waits = [
            Some(self.engine_due - wall),
            pool.map(|d| i64::try_from(d.saturating_sub(smp_now)).unwrap_or(i64::MAX)),
            self.waiters.next_deadline().map(|d| d - wall),
            (self.files.next_deadline())
                .map(|d| i64::try_from(d.saturating_sub(smp_now)).unwrap_or(i64::MAX)),
        ];
        let soonest = waits.into_iter().flatten().min().unwrap_or(i64::MAX);
        let floor = i64::try_from(MIN_SLEEP.as_millis()).unwrap_or(10);
        let ceiling = i64::try_from(IDLE.as_millis()).unwrap_or(5000);
        u64::try_from(soonest.clamp(floor, ceiling)).unwrap_or(0)
    }

    /// The network closes and every waiting call fails with `closed`; the store goes with it.
    pub(super) fn close(mut self) -> Outcome {
        self.files.close();
        self.engine.agent.close();
        Outcome {
            calls: Vec::new(),
            settled: self.waiters.close(),
            heard: if self.layered {
                vec![super::layer::Heard::Exited]
            } else {
                Vec::new()
            },
        }
    }
}
