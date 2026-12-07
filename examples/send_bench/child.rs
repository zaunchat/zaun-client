//! The peers' process (`BENCH_ROLE=peers`): joins the links the host writes on stdin, keeps every peer online, sends or answers when told, and counts what reaches the peers.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use simplex_client::{ChatRef, Client, Event};

use crate::{TAG, frame};

const WAIT: Duration = Duration::from_secs(120);

/// What every peer's event thread shares.
#[derive(Default)]
struct Shared {
    /// Texts and data from the host that reached a peer.
    got: AtomicUsize,
    /// Each text from the host is answered with one, for ping-pong rounds.
    echo: AtomicBool,
}

struct Peer {
    client: Client,
    host: ChatRef,
}

fn join(root: &Path, relay: &str, i: usize, link: &str, shared: &Arc<Shared>) -> Peer {
    let client = Client::builder(root.join(format!("p{i}")))
        .name(format!("p{i}"))
        .key("key")
        .relay(relay)
        .data_tag(TAG)
        .log(std::io::sink())
        .start()
        .expect("start a peer");
    client.connect(link).expect("join the invitation");
    let host = loop {
        if let Event::FriendAdd(f) = client.next_event(WAIT).expect("the host as a friend") {
            break ChatRef::Direct(f.id());
        }
    };
    let (events, me, shared) = (client.events(), client.clone(), Arc::clone(shared));
    std::thread::spawn(move || {
        for e in events {
            match e {
                Event::Message(m) if !m.mine() => {
                    shared.got.fetch_add(1, Ordering::Relaxed);
                    if shared.echo.load(Ordering::Relaxed) {
                        let _ = me.send(host, "pong");
                    }
                }
                Event::Data { .. } => _ = shared.got.fetch_add(1, Ordering::Relaxed),
                _ => {}
            }
        }
    });
    Peer { client, host }
}

/// Every peer queues `m` texts or data messages to the host, all at once.
fn send(peers: &[Peer], m: usize, data: bool) {
    for i in 0..m {
        for p in peers {
            if data {
                p.client
                    .send_data(p.host, TAG, frame(i), "")
                    .expect("queue data");
            } else {
                p.client
                    .send(p.host, "x".repeat(160).as_str())
                    .expect("queue a text");
            }
        }
    }
}

pub fn run() {
    let relay = std::env::var("SIMPLEX_TEST_SMP").expect("SIMPLEX_TEST_SMP");
    let root: PathBuf = std::env::var("BENCH_PEERS_DIR")
        .expect("BENCH_PEERS_DIR")
        .into();
    let shared = Arc::new(Shared::default());
    let mut peers: Vec<Peer> = Vec::new();
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("a line from the host");
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["join", links @ ..] => {
                let base = peers.len();
                let joined: Vec<Peer> = std::thread::scope(|s| {
                    let jobs: Vec<_> = links
                        .iter()
                        .enumerate()
                        .map(|(j, l)| {
                            let (root, relay, shared) = (&root, &relay, &shared);
                            s.spawn(move || join(root, relay, base + j, l, shared))
                        })
                        .collect();
                    jobs.into_iter()
                        .map(|j| j.join().expect("a peer"))
                        .collect()
                });
                peers.extend(joined);
                writeln!(out, "joined {}", peers.len()).expect("stdout");
            }
            ["send", m, kind] => {
                send(&peers, m.parse().expect("a count"), *kind == "data");
                writeln!(out, "queued").expect("stdout");
            }
            ["echo", on] => {
                shared.echo.store(*on == "on", Ordering::Relaxed);
                writeln!(out, "echo").expect("stdout");
            }
            ["count"] => {
                writeln!(out, "got {}", shared.got.load(Ordering::Relaxed)).expect("stdout")
            }
            _ => break,
        }
    }
    std::thread::scope(|s| {
        for p in &peers {
            s.spawn(|| p.client.close());
        }
    });
}
