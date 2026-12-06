//! A host's fan-out, measured: one client sends `BENCH_M` messages to each of `BENCH_N` friends through a local smp-server (`scripts/send-bench.sh` runs it in a network namespace).
#![allow(
    clippy::disallowed_methods,
    reason = "a benchmark times real work with the real clock"
)]
#![allow(clippy::expect_used, reason = "a benchmark stops at the first failure")]

mod cpu;
mod peers;
mod pump;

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

/// Sends `per` messages to every friend, all queued at once, and waits for every `Sent`.
fn fan_out(host: &Client, pump: &Pump, friends: &[i64], per: usize) -> Duration {
    let start = Instant::now();
    let goal = pump.sent() + friends.len() * per;
    for i in 0..per {
        for f in friends {
            host.send_data(ChatRef::Direct(*f), TAG, frame(i), "")
                .expect("queue a send");
        }
    }
    pump.wait_sent(goal, Duration::from_secs(600));
    start.elapsed()
}

fn main() {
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
        .log(std::io::sink())
        .start()
        .expect("start the host");
    let pump = Pump::spawn(&host);
    let t = Instant::now();
    let friends = peers::connect_all(&host, &pump, &relay, &root, n, var("BENCH_WAVE", 16));
    eprintln!(
        "{n} friends connected in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    std::thread::sleep(Duration::from_secs(3));

    let before = cpu::Snapshot::take();
    let first = fan_out(&host, &pump, &friends, 1);
    // Idle, so a profile of the run can find where the fan-out starts.
    std::thread::sleep(Duration::from_secs(3));
    let warm = cpu::Snapshot::take();
    let wall = fan_out(&host, &pump, &friends, m);
    let after = cpu::Snapshot::take();

    println!("N={n} M={m} failed={}", pump.failed());
    cpu::report("first message to each friend", n, first, &before, &warm);
    cpu::report("fan-out", n * m, wall, &warm, &after);
    host.close();
    let _ = std::fs::remove_dir_all(&root);
}
