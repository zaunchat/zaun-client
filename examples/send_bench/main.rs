//! A host's traffic, measured: one client and `BENCH_N` friends on a local smp-server (`scripts/send-bench.sh` runs it in a network namespace), with the friends offline (`BENCH_MODE=offline`, a fan-out) or online in a process of their own (`online`: fan-outs both ways and ping-pong rounds).
#![allow(
    clippy::disallowed_methods,
    reason = "a benchmark times real work with the real clock"
)]
#![allow(clippy::expect_used, reason = "a benchmark stops at the first failure")]

mod child;
mod cpu;
mod online;
mod peers;
mod pump;
mod remote;

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use simplex_client::{ChatRef, Client};

use pump::Pump;

const TAG: &str = "bench.frame";

fn var(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A frame the size of a typical community event.
fn frame(i: usize) -> Map<String, Value> {
    let Value::Object(m) = json!({"seq": i, "body": "x".repeat(160)}) else {
        unreachable!("a json object literal")
    };
    m
}

/// Sends `per` messages to every friend, all queued at once, and waits for every `Sent`:
/// application data, or texts when `text`.
fn fan_out(host: &Client, pump: &Pump, friends: &[i64], per: usize, text: bool) -> Duration {
    let start = Instant::now();
    let goal = pump.sent() + friends.len() * per;
    let body = "x".repeat(160);
    for i in 0..per {
        for f in friends {
            let chat = ChatRef::Direct(*f);
            if text {
                host.send(chat, &body).expect("queue a text");
            } else {
                host.send_data(chat, TAG, frame(i), "")
                    .expect("queue a send");
            }
        }
    }
    pump.wait_sent(goal, Duration::from_secs(600));
    start.elapsed()
}

/// The friends offline while the host sends: no ratchet steps, receipts or receiving.
fn offline(host: &Client, pump: &Pump, relay: &str, root: &std::path::Path, n: usize, m: usize) {
    let friends = peers::connect_all(host, pump, relay, root, n, var("BENCH_WAVE", 16));
    std::thread::sleep(Duration::from_secs(3));
    let before = cpu::Snapshot::take();
    let first = fan_out(host, pump, &friends, 1, false);
    // Idle, so a profile of the run can find where the fan-out starts.
    std::thread::sleep(Duration::from_secs(3));
    let warm = cpu::Snapshot::take();
    let wall = fan_out(host, pump, &friends, m, false);
    let after = cpu::Snapshot::take();
    println!("N={n} M={m} failed={}", pump.failed());
    cpu::report("first message to each friend", n, first, &before, &warm);
    cpu::report("fan-out", n * m, wall, &warm, &after);
}

/// The host's log on stderr with `BENCH_LOG` set, else nowhere.
fn host_log() -> Box<dyn std::io::Write + Send> {
    if std::env::var_os("BENCH_LOG").is_some() {
        Box::new(std::io::stderr())
    } else {
        Box::new(std::io::sink())
    }
}

fn main() {
    if std::env::var("BENCH_ROLE").is_ok_and(|r| r == "peers") {
        return child::run();
    }
    let (n, m) = (var("BENCH_N", 100), var("BENCH_M", 10));
    let relay = std::env::var("SIMPLEX_TEST_SMP").expect("SIMPLEX_TEST_SMP");
    let root = std::env::var("BENCH_DIR").map_or_else(
        |_| std::env::temp_dir().join(format!("simplex-send-bench-{}", std::process::id())),
        Into::into,
    );
    let _ = std::fs::remove_dir_all(&root);
    let host = Client::builder(root.join("host"))
        .name("host")
        .key("key")
        .relay(relay.clone())
        .data_tag(TAG)
        .log(host_log())
        .start()
        .expect("start the host");
    let pump = Pump::spawn(&host);
    eprintln!("host pid {}", std::process::id());
    match std::env::var("BENCH_MODE").as_deref() {
        Ok("online") => online::run(&host, &pump, &root, n, m),
        Ok("offline") | Err(_) => offline(&host, &pump, &relay, &root, n, m),
        Ok(other) => panic!("BENCH_MODE {other}: offline or online"),
    }
    host.close();
    let _ = std::fs::remove_dir_all(&root);
}
