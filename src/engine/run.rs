//! The engine thread's loop: requests, SMP events, the writer and the agent's timers, in turns whose store writes commit together.

use crate::types::{Event, Request};
use crossbeam_channel::{Receiver, Select, Sender, never};

use super::agent_port::AgentPort;
use super::durable::MAX_WAITING;
use super::machine::{Engine, OUT_CAP};

/// Runs until the requests end (their sender dropped) or the writer is gone, then hands what is left
/// to the writer. The agent's network is closed; dropping the engine closes the store.
pub fn run<A: AgentPort>(
    mut engine: Engine<A>,
    requests: &Receiver<Request>,
    smp: Receiver<A::Smp>,
    events: &Sender<Event>,
) {
    serve(&mut engine, requests, smp, events);
    engine.settle_sync();
    engine.agent.close();
}

fn serve<A: AgentPort>(
    engine: &mut Engine<A>,
    requests: &Receiver<Request>,
    smp: Receiver<A::Smp>,
    events: &Sender<Event>,
) {
    let mut smp = smp;
    let jobs = engine.job_results();
    let syncs = engine.synced_events();
    loop {
        let mut sel = Select::new();
        // A writer that falls behind stops the requests and the network until it catches up;
        // so does a store sync that falls behind.
        let room = engine.out_len() < OUT_CAP && engine.waiting_for_sync() < MAX_WAITING;
        let synced = syncs.as_ref().map(|s| sel.recv(s));
        let req = room.then(|| sel.recv(requests));
        let net = room.then(|| sel.recv(&smp));
        let job = room.then(|| sel.recv(&jobs));
        let out = engine.has_out().then(|| sel.send(events));
        let Ok(op) = sel.select_timeout(engine.sleep_for()) else {
            engine.begin_turn();
            engine.tick();
            if !engine.end_turn() {
                break;
            }
            continue;
        };
        let i = op.index();
        if let (Some(s), Some(syncs)) = (synced, syncs.as_ref())
            && i == s
        {
            let done = op
                .recv(syncs)
                .unwrap_or_else(|_| Err("the sync thread ended".into()));
            if !engine.on_synced(done) {
                break;
            }
            continue;
        }
        if Some(i) == out {
            // `has_out` above means there is one; the selected send must be completed.
            let Some(e) = engine.pop_out() else { continue };
            if op.send(events, e).is_err() {
                return;
            }
            continue;
        }
        // The commands this turn makes share a write: a reply that waits behind another's
        // unacknowledged one (a relay without TCP_NODELAY) costs a round trip.
        engine.begin_turn();
        if Some(i) == req {
            match op.recv(requests) {
                Ok(r) => engine.on_request(r),
                Err(_) => {
                    let _ = engine.end_turn();
                    break;
                }
            }
            more(engine, requests, &smp);
        } else if Some(i) == net {
            match op.recv(&smp) {
                Ok(e) => engine.on_smp(e),
                // Nobody sends any more: wait on the others alone.
                Err(_) => smp = never(),
            }
            more(engine, requests, &smp);
        } else if Some(i) == job {
            // The engine holds a sender, so the channel never closes while it runs.
            if let Ok(d) = op.recv(&jobs) {
                engine.on_job(d);
            }
        }
        if !engine.end_turn() {
            break;
        }
    }
    while let Some(e) = engine.pop_out() {
        if events.send(e).is_err() {
            return;
        }
    }
}

/// How many more requests and network events a turn takes, beyond the one it woke for, while
/// they are waiting: one commit for many messages, and a bound on how long the turn's first
/// command waits for the others.
const TURN_MORE: usize = 16;

/// Takes the requests and network events already waiting into the turn, up to `TURN_MORE`
/// of each, while the writer keeps up.
fn more<A: AgentPort>(
    engine: &mut Engine<A>,
    requests: &Receiver<Request>,
    smp: &Receiver<A::Smp>,
) {
    for _ in 0..TURN_MORE {
        if engine.out_len() >= OUT_CAP {
            return;
        }
        let r = requests.try_recv().ok().map(|r| engine.on_request(r));
        let e = smp.try_recv().ok().map(|e| engine.on_smp(e));
        if r.is_none() && e.is_none() {
            return;
        }
    }
}
