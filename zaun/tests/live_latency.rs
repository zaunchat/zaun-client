//! What members feel, measured end to end through a real `zaun-host` and a local `smp-server`:
//! a post's way to another member, reactions, edits, deletes, typing, history pages and a
//! member's catch-up after being away. Prints one table of p50 / p95 / max per scenario.
//!
//! ```sh
//! export ZAUN_LIVE_SMP=smp://<fingerprint>@127.0.0.1:<port>   # a LOCAL relay only
//! cargo test --release -p zaun-client --test live_latency -- --ignored --nocapture
//! ```
//!
//! The host's message and reaction budgets are raised and its duplicate checks are off: what
//! is measured is the way there.
//! `ZAUN_LATENCY_N` sets the samples per scenario (default 30). To add a relay's round trip,
//! run it in a private network namespace with `tc qdisc add dev lo root netem delay 25ms`
//! (`scripts/latency.sh` does both); every hop (client → relay → host → relay → member) then
//! pays it, as over a real relay.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(
    clippy::disallowed_methods,
    reason = "latency is measured on the real clock with real threads"
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zaun_client::protocol::crypto::SecretKey;
use zaun_client::{Client, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    let host = smp.rsplit_once('@').map(|(_, h)| h).unwrap_or_default();
    assert!(
        host.starts_with("127."),
        "live tests only use a local relay, got {host}"
    );
    Some(smp)
}

fn samples() -> usize {
    std::env::var("ZAUN_LATENCY_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(30)
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-live-test-only")
        .relay(smp)
        .log(timed_log(name))
        .all_channels(true)
        .start()
        .unwrap()
}

/// With `LIVE_DIR` set, the SimpleX log of client `name` goes to `$LIVE_DIR/<name>.<n>.log`,
/// each line stamped with the ms since the epoch; else nowhere.
fn timed_log(name: &str) -> Box<dyn std::io::Write + Send> {
    struct Stamped(std::fs::File, bool);
    impl std::io::Write for Stamped {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            for line in buf.split_inclusive(|b| *b == b'\n') {
                if self.1 {
                    let us = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_micros());
                    write!(self.0, "{}.{:03} ", us / 1000, us % 1000)?;
                }
                self.0.write_all(line)?;
                self.1 = line.ends_with(b"\n");
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    let Some(dir) = std::env::var_os("LIVE_DIR") else {
        return Box::new(std::io::sink());
    };
    let mut n = 0;
    let path = loop {
        let p = Path::new(&dir).join(format!("{name}.{n}.log"));
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    Box::new(Stamped(std::fs::File::create(path).unwrap(), true))
}

/// A pause of 100–219 ms, a different one for each `i`: a person acts at no fixed moment,
/// and a fixed one can fall in step with the clients' own timers (an ack's 100 ms wait for a
/// command to go with) and measure that coincidence.
fn pause(i: usize) {
    let spread = u64::try_from(i * 37 % 120).unwrap();
    std::thread::sleep(Duration::from_millis(100 + spread));
}

/// Message and reaction budgets far above what a scenario spends: a burst then measures the
/// relays and the host, not the rate limits (which refuse it and say when to send again).
fn roomy_budgets(config: &mut HostConfig) {
    for rule in ["member.messages", "member.reactions"] {
        config.limits.rules.push((rule.to_owned(), 10_000, 60_000));
    }
    // The scenarios' posts differ in a number only: the same shape, which the host refuses
    // past a few a minute.
    config.limits.abuse.duplicates = 0;
    config.limits.abuse.near_duplicates = 0;
}

/// What an observer saw, keyed by what it was about, with when it arrived.
#[derive(Default)]
struct Seen {
    at: HashMap<String, Instant>,
}

/// Records every event of `c` that a scenario waits for, on a thread of its own.
fn observe(c: &Client) -> Arc<Mutex<Seen>> {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (c, out) = (c.clone(), Arc::clone(&seen));
    std::thread::spawn(move || {
        for e in c.events() {
            let now = Instant::now();
            let key = match e {
                Event::MessageCreate(m) => format!("create {}", m.content()),
                Event::MessageUpdate { content, .. } => format!("update {content}"),
                Event::MessageDelete { message, .. } => format!("delete {}", message.id()),
                Event::ReactionAdd(r) => format!("react {} {}", r.message.id(), r.emoji),
                Event::TypingStart { .. } => "typing".to_owned(),
                Event::TypingStop { .. } => "typing stop".to_owned(),
                Event::Ready(c) => format!("ready {}", c.id()),
                _ => continue,
            };
            out.lock().unwrap().at.entry(key).or_insert(now);
        }
    });
    seen
}

/// Waits until `key` was seen, and returns when.
fn seen_at(seen: &Arc<Mutex<Seen>>, key: &str, secs: u64) -> Instant {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(at) = seen.lock().unwrap().at.get(key) {
            return *at;
        }
        assert!(Instant::now() < deadline, "never saw {key:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// With `ZAUN_LATENCY_TRACE`, a stamped line naming the step that starts (for traces).
fn mark(what: &str) {
    if std::env::var_os("ZAUN_LATENCY_TRACE").is_some() {
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        eprintln!("TRACE {ms:.1} MARK {what}");
    }
}

fn forget(seen: &Arc<Mutex<Seen>>, key: &str) {
    seen.lock().unwrap().at.remove(key);
}

/// One row: p50 / p95 / max of `ms`.
struct Row {
    name: &'static str,
    ms: Vec<f64>,
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn report(rows: &[Row]) {
    let pct = |v: &[f64], p: f64| {
        let i = ((v.len() as f64 - 1.0) * p).round() as usize;
        v[i]
    };
    println!("\n| scenario | n | p50 ms | p95 ms | max ms |\n|---|---|---|---|---|");
    for r in rows {
        let mut v = r.ms.clone();
        v.sort_by(f64::total_cmp);
        if v.is_empty() {
            continue;
        }
        println!(
            "| {} | {} | {:.1} | {:.1} | {:.1} |",
            r.name,
            v.len(),
            pct(&v, 0.5),
            pct(&v, 0.95),
            v[v.len() - 1]
        );
    }
    if let Ok(path) = std::env::var("ZAUN_LATENCY_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for r in rows {
            let mut v = r.ms.clone();
            v.sort_by(f64::total_cmp);
            if !v.is_empty() {
                writeln!(
                    f,
                    "{}\t{}\t{:.1}\t{:.1}\t{:.1}",
                    r.name,
                    v.len(),
                    pct(&v, 0.5),
                    pct(&v, 0.95),
                    v[v.len() - 1]
                )
                .unwrap();
            }
        }
    }
}

#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn what_members_feel() {
    let Some(smp) = local_smp() else { return };
    let n = samples();
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key,
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    roomy_budgets(&mut config);
    if std::env::var_os("ZAUN_LIVE_HOST_DEBUG").is_some() {
        config.log_level = zaun_host::log::Level::Debug;
    }
    let host = Host::start(config).unwrap();

    let owner = client(dir.path(), "owner", &smp);
    let community = owner
        .create_community(host.address(), host_public, "Latency", "Owner")
        .unwrap();
    let general = community.channels()[0].clone();
    let link = community.create_invite(0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    let joined = member.join(&link, "Member").unwrap();
    let mine = joined.channel(general.id());
    // Both look at the channel, as two people talking in it would.
    general.view().unwrap();
    mine.view().unwrap();
    let owners = observe(&owner);
    let mut rows = Vec::new();

    // Warm up: ratchets settled, queues subscribed, both views said.
    for i in 0..5 {
        mine.send(format!("warm {i}").as_str()).unwrap();
        seen_at(&owners, &format!("create warm {i}"), 30);
    }
    std::thread::sleep(Duration::from_millis(500));

    // 1. A post at a quiet moment: the host's answer to the sender, and the other member's
    // event. One post at a time, 300 ms apart.
    let (mut accept, mut visible) = (Vec::new(), Vec::new());
    for i in 0..n {
        let text = format!("idle {i}");
        let t0 = Instant::now();
        mine.send(text.as_str()).unwrap();
        accept.push(ms(t0.elapsed()));
        visible.push(ms(seen_at(&owners, &format!("create {text}"), 30) - t0));
        std::thread::sleep(Duration::from_millis(300));
    }
    rows.push(Row {
        name: "post: sender's answer (idle)",
        ms: accept,
    });
    rows.push(Row {
        name: "post: seen by the other (idle)",
        ms: visible,
    });

    // 2. A burst: n pending posts at once, each measured from when it was handed over.
    let mut started = Vec::new();
    for i in 0..n {
        let text = format!("burst {i}");
        started.push((text.clone(), Instant::now()));
        mine.send_pending(text.as_str()).unwrap();
    }
    let burst: Vec<f64> = started
        .iter()
        .map(|(text, t0)| ms(seen_at(&owners, &format!("create {text}"), 60) - *t0))
        .collect();
    if std::env::var_os("ZAUN_LATENCY_TRACE").is_some() {
        eprintln!("burst: {burst:?}");
    }
    rows.push(Row {
        name: "post: seen by the other (burst)",
        ms: burst,
    });
    if std::env::var("ZAUN_LATENCY_ONLY").as_deref() == Ok("posts") {
        report(&rows);
        return;
    }
    std::thread::sleep(Duration::from_millis(500));

    // 3. Reactions, edits and deletes on posts of the member's, seen by the owner.
    let mut posts = Vec::new();
    for i in 0..n {
        let text = format!("target {i}");
        posts.push(mine.send(text.as_str()).unwrap());
        seen_at(&owners, &format!("create {text}"), 30);
    }
    let (mut react, mut edit, mut delete) = (Vec::new(), Vec::new(), Vec::new());
    for (i, p) in posts.iter_mut().enumerate() {
        let t0 = Instant::now();
        p.react("👍").unwrap();
        react.push(ms(
            seen_at(&owners, &format!("react {} 👍", p.id()), 30) - t0
        ));
        pause(2 * i);
        let text = format!("edited {i}");
        let t0 = Instant::now();
        p.edit(text.as_str()).unwrap();
        edit.push(ms(seen_at(&owners, &format!("update {text}"), 30) - t0));
        pause(2 * i + 1);
    }
    for (i, p) in posts.iter().take(n.min(15)).enumerate() {
        let t0 = Instant::now();
        p.delete().unwrap();
        delete.push(ms(seen_at(&owners, &format!("delete {}", p.id()), 30) - t0));
        pause(i);
    }
    rows.push(Row {
        name: "reaction: seen by the other",
        ms: react,
    });
    rows.push(Row {
        name: "edit: seen by the other",
        ms: edit,
    });
    rows.push(Row {
        name: "delete: seen by the other",
        ms: delete,
    });

    // 4. Typing: a start after the host's 3 s throttle, seen by the owner (who views).
    let mut typing = Vec::new();
    for _ in 0..n.min(8) {
        forget(&owners, "typing");
        std::thread::sleep(Duration::from_millis(3_200));
        let t0 = Instant::now();
        mine.start_typing().unwrap();
        typing.push(ms(seen_at(&owners, "typing", 30) - t0));
        mine.stop_typing().unwrap();
    }
    rows.push(Row {
        name: "typing: start seen by the other",
        ms: typing,
    });

    // 4b. A post right after a typing signal, as a composer sends them: the post's answer
    // and its arrival, after the host's 3 s typing throttle so the signal really goes.
    let (mut accept, mut visible) = (Vec::new(), Vec::new());
    for i in 0..n.min(10) {
        std::thread::sleep(Duration::from_millis(3_200));
        let text = format!("typed {i}");
        let t0 = Instant::now();
        mine.start_typing().unwrap();
        mine.send(text.as_str()).unwrap();
        accept.push(ms(t0.elapsed()));
        visible.push(ms(seen_at(&owners, &format!("create {text}"), 30) - t0));
    }
    rows.push(Row {
        name: "post after typing: sender's answer",
        ms: accept,
    });
    rows.push(Row {
        name: "post after typing: seen by the other",
        ms: visible,
    });

    // 5. History: the newest page and an older one, as a channel switch asks for them.
    let theirs = community.channel(general.id());
    let (mut newest, mut older) = (Vec::new(), Vec::new());
    for _ in 0..n.min(15) {
        mark("history newest");
        let t0 = Instant::now();
        let page = theirs.messages(None, 50).unwrap();
        newest.push(ms(t0.elapsed()));
        let before = page
            .iter()
            .map(zaun_client::Message::sequence)
            .min()
            .unwrap();
        let t0 = Instant::now();
        theirs.messages(Some(before), 50).unwrap();
        older.push(ms(t0.elapsed()));
    }
    rows.push(Row {
        name: "history: newest 50",
        ms: newest,
    });
    rows.push(Row {
        name: "history: older 50",
        ms: older,
    });

    // 6. Away and back: the member's app closes, the owner posts 20 (then 100), the app
    // starts again. The rounds after the first close a client that has just caught up.
    let mut member = member;
    for (misses, rounds) in [(20, 3), (100, 2)] {
        let away = away_and_back(
            &mut member,
            &community,
            general.id(),
            misses,
            rounds,
            &smp,
            dir.path(),
        );
        rows.extend(away);
    }

    report(&rows);
    owner.close();
    member.close();
    host.stop();
}

/// Closes `member`'s app `rounds` times; each time the owner posts `misses` messages, and the
/// app starts again. Rows: the store's open, app start to ready, and to the last missed post.
fn away_and_back(
    member: &mut Client,
    community: &zaun_client::Community,
    channel: zaun_client::protocol::ids::ChannelId,
    misses: usize,
    rounds: usize,
    smp: &str,
    dir: &Path,
) -> Vec<Row> {
    let (mut started, mut ready, mut caught_up) = (Vec::new(), Vec::new(), Vec::new());
    for round in 0..rounds {
        member.close();
        for i in 0..misses {
            community
                .channel(channel)
                .send(format!("away {misses} {round} {i}").as_str())
                .unwrap();
        }
        mark("restart");
        let t0 = Instant::now();
        *member = client(dir, "member", smp);
        started.push(ms(t0.elapsed()));
        mark("started");
        let members = observe(member);
        seen_at(&members, &format!("ready {}", community.id()), 60);
        ready.push(ms(t0.elapsed()));
        let last = misses - 1;
        seen_at(
            &members,
            &format!("create away {misses} {round} {last}"),
            120,
        );
        caught_up.push(ms(t0.elapsed()));
    }
    let name = |what: &str| -> &'static str {
        Box::leak(format!("restart, {misses} missed: {what}").into_boxed_str())
    };
    vec![
        Row {
            name: name("store open, client started"),
            ms: started,
        },
        Row {
            name: name("app start to ready"),
            ms: ready,
        },
        Row {
            name: name("app start to the last missed post"),
            ms: caught_up,
        },
    ]
}

/// A busy channel: `ZAUN_BUSY_RATE` posts a second (default 20) for `ZAUN_BUSY_SECS` (default
/// 10), taking turns among the owner and `ZAUN_BUSY_VIEWERS` members (default 8), who all view
/// it. Every member must get every other member's post; the table gives how long each took to
/// arrive, from its send.
#[test]
#[ignore = "needs a local smp-server: set ZAUN_LIVE_SMP"]
fn a_busy_channel() {
    let Some(smp) = local_smp() else { return };
    let env = |k: &str, d: usize| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (rate, secs, viewers) = (
        env("ZAUN_BUSY_RATE", 20),
        env("ZAUN_BUSY_SECS", 10),
        env("ZAUN_BUSY_VIEWERS", 8),
    );
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let host_public = host_key.public_key();
    let passphrase = Passphrase::new("zaun-client-live-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key,
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    roomy_budgets(&mut config);
    let host = Host::start(config).unwrap();
    let owner = client(dir.path(), "owner", &smp);
    let community = owner
        .create_community(host.address(), host_public, "Busy", "Owner")
        .unwrap();
    let general = community.channels()[0].clone();
    let link = community.create_invite(0, None).unwrap();
    let mut seen = vec![observe(&owner)];
    let mut chans = vec![general.clone()];
    let mut clients = Vec::new();
    for i in 0..viewers {
        let name = format!("viewer{i}");
        let c = client(dir.path(), &name, &smp);
        let joined = c.join(&link, &name).unwrap();
        let ch = joined.channel(general.id());
        ch.view().unwrap();
        seen.push(observe(&c));
        chans.push(ch);
        clients.push(c);
    }
    general.view().unwrap();
    // Warm up every connection both ways.
    for (k, ch) in chans.iter().enumerate() {
        ch.send(format!("warm {k}").as_str()).unwrap();
    }
    for (j, s) in seen.iter().enumerate() {
        for k in (0..chans.len()).filter(|k| *k != j) {
            seen_at(s, &format!("create warm {k}"), 60);
        }
    }
    std::thread::sleep(Duration::from_secs(1));

    let total = rate * secs;
    let gap = Duration::from_secs_f64(1.0 / rate as f64);
    let start = Instant::now();
    let mut sent_at = Vec::with_capacity(total);
    for i in 0..total {
        let due = start + gap * u32::try_from(i).unwrap();
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        sent_at.push(Instant::now());
        chans[i % chans.len()]
            .send_pending(format!("busy {i}").as_str())
            .unwrap();
    }
    let mut delays = Vec::with_capacity(total * viewers);
    let mut last = start;
    for (j, s) in seen.iter().enumerate() {
        for (i, t0) in sent_at.iter().enumerate() {
            if i % chans.len() == j {
                continue;
            }
            let at = seen_at(s, &format!("create busy {i}"), 120);
            last = last.max(at);
            delays.push(ms(at - *t0));
        }
    }
    println!(
        "busy channel: {rate}/s for {secs} s to {viewers} viewers; all arrived {:.0} ms after the last send",
        ms(last - *sent_at.last().unwrap())
    );
    report(&[Row {
        name: "busy channel: post seen by each viewer",
        ms: delays,
    }]);
    for c in &clients {
        c.close();
    }
    owner.close();
    host.stop();
}
