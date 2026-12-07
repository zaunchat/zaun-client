//! The friends online in a process of their own: the host's fan-out of data and of texts (whose receipts come back), the friends' messages to the host, and ping-pong rounds, where every message turns the ratchet.

use std::path::Path;
use std::time::{Duration, Instant};

use simplex_client::Client;

use crate::cpu::{self, Snapshot};
use crate::pump::Pump;
use crate::remote::Peers;
use crate::{fan_out, var};

const LIMIT: Duration = Duration::from_secs(600);

fn pq_count(host: &Client) -> String {
    let friends = host.friends();
    let pq = friends.iter().filter(|f| f.info().pq).count();
    format!("{pq}/{} friends with PQ on", friends.len())
}

/// Idle between phases, so receipts settle and a profile can tell the phases apart.
fn pause() -> Snapshot {
    std::thread::sleep(Duration::from_secs(3));
    Snapshot::take()
}

pub fn run(host: &Client, pump: &Pump, root: &Path, n: usize, m: usize) {
    let mut peers = Peers::spawn(root);
    let _ = cpu::PEERS_PID.set(peers.pid());
    let t = Instant::now();
    let friends = peers.connect_all(host, pump, n, var("BENCH_WAVE", 16));
    eprintln!(
        "{n} friends connected in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    println!("N={n} M={m} online; {}", pq_count(host));
    let msgs = n * m;

    let a = pause();
    let start = Instant::now();
    fan_out(host, pump, &friends, m, false);
    peers.wait_got(msgs, LIMIT);
    cpu::report(
        "out data (until every friend got it)",
        msgs,
        start.elapsed(),
        &a,
        &Snapshot::take(),
    );

    let a = pause();
    let (start, delivered) = (Instant::now(), pump.delivered());
    fan_out(host, pump, &friends, m, true);
    pump.wait_delivered(delivered + msgs, LIMIT);
    cpu::report(
        "out text (until every receipt came back)",
        msgs,
        start.elapsed(),
        &a,
        &Snapshot::take(),
    );

    let a = pause();
    let (start, got) = (Instant::now(), pump.got());
    peers.send(m, true);
    pump.wait_got(got + msgs, LIMIT);
    cpu::report(
        "in data (until the host got all)",
        msgs,
        start.elapsed(),
        &a,
        &Snapshot::take(),
    );

    let a = pause();
    let (start, got) = (Instant::now(), pump.got());
    peers.send(m, false);
    pump.wait_got(got + msgs, LIMIT);
    cpu::report(
        "in text (until the host got all)",
        msgs,
        start.elapsed(),
        &a,
        &Snapshot::take(),
    );

    peers.echo(true);
    let a = pause();
    let start = Instant::now();
    let body = "x".repeat(160);
    for _ in 0..m {
        let got = pump.got();
        for f in &friends {
            host.send(simplex_client::ChatRef::Direct(*f), &body)
                .expect("queue a text");
        }
        pump.wait_got(got + n, LIMIT);
    }
    let b = Snapshot::take();
    cpu::report(
        "ping-pong (each round: a text out, its answer in)",
        2 * msgs,
        start.elapsed(),
        &a,
        &b,
    );
    peers.echo(false);
    println!("failed={}; {}", pump.failed(), pq_count(host));
    peers.quit();
}
