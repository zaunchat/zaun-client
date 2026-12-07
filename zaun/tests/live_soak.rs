//! A soak over a bad network: two members post in three channels through a real `zaun-host`
//! and a local `smp-server` while the link drops packets, lags, reorders and goes down, the
//! member's app is killed and restarted mid-send, and the host restarts. Every post must reach
//! the other member exactly once, in order per channel, with nobody stuck.
//!
//! Run it with `scripts/flaky-net.sh`, which builds it, makes a private network namespace (so
//! `tc netem` on its loopback touches nothing else) and starts the relay. By hand:
//!
//! ```sh
//! ZAUN_SOAK_NETNS=1 ZAUN_LIVE_SMP=smp://<fp>@127.0.0.1:<port> \
//!   cargo test -p zaun-client --test live_soak -- --ignored --nocapture
//! ```
//!
//! `ZAUN_SOAK_SECS` stretches or shrinks the schedule (default 360 s); `SOAK_REPORT` names a
//! file the summary line is appended to; `ZAUN_SOAK_NO_NETWORK_CHANGED` leaves out the
//! `network_changed` calls after outages.
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(
    clippy::disallowed_methods,
    reason = "a soak runs on the real clock and real threads"
)]

#[path = "soak/net.rs"]
mod net;
#[path = "soak/tally.rs"]
mod tally;

use std::path::Path;
use std::time::Duration;

use zaun_client::protocol::crypto::SecretKey;
use zaun_client::protocol::model::ChannelKind;
use zaun_client::{Client, Event};
use zaun_community_engine::CreationPolicy;
use zaun_host::{Host, HostConfig, Passphrase};

use net::{Profile, Step};
use tally::{Side, Tally};

fn local_smp() -> Option<String> {
    let smp = std::env::var("ZAUN_LIVE_SMP").ok()?;
    assert!(smp.contains("@127."), "live tests only use a local relay");
    Some(smp)
}

fn client(dir: &Path, name: &str, smp: &str) -> Client {
    Client::builder(dir.join(name))
        .name(name)
        .key("zaun-client-soak-test-only")
        .relay(smp)
        .log(log_sink(name))
        .all_channels(true)
        .start()
        .unwrap()
}

/// `$ZAUN_SOAK_LOG_DIR/<name>.<n>.log`, each line stamped with ms since the epoch, else nowhere.
fn log_sink(name: &str) -> Box<dyn std::io::Write + Send> {
    struct Stamped(std::fs::File, bool);
    impl std::io::Write for Stamped {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            for line in buf.split_inclusive(|b| *b == b'\n') {
                if self.1 {
                    let ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis());
                    write!(self.0, "{ms} ")?;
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
    let Some(dir) = std::env::var_os("ZAUN_SOAK_LOG_DIR") else {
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

fn wait_ready(c: &Client, secs: u64) {
    let deadline = c.now_ms() + secs * 1000;
    while c.now_ms() < deadline {
        if let Some(Event::Ready(_)) = c.next_event(Duration::from_millis(200)) {
            return;
        }
    }
    panic!("not ready within {secs} s");
}

#[test]
#[ignore = "needs a local smp-server in a private network namespace: scripts/flaky-net.sh"]
fn every_post_arrives_once_and_in_order_over_a_bad_network() {
    let Some(smp) = local_smp() else { return };
    let dir = tempfile::tempdir().unwrap();
    let host_key = SecretKey::generate().unwrap();
    let passphrase = Passphrase::new("zaun-client-soak-test-only".to_owned().into()).unwrap();
    let mut config = HostConfig::new(
        dir.path().join("host"),
        host_key.clone(),
        passphrase,
        vec![smp.clone()],
    );
    config.creation = CreationPolicy::Open;
    if std::env::var_os("ZAUN_SOAK_LOG_DIR").is_some() {
        config.log_level = zaun_host::log::Level::Debug;
    }
    let mut host = Some(Host::start(config.clone()).unwrap());
    let address = host.as_ref().unwrap().address().to_owned();

    let owner = client(dir.path(), "owner", &smp);
    let community = owner
        .create_community(&address, host_key.public_key(), "Soak", "Owner")
        .unwrap();
    community.create_channel("two", ChannelKind::Text).unwrap();
    community
        .create_channel("three", ChannelKind::Text)
        .unwrap();
    let link = community.create_invite(0, None).unwrap();
    let member = client(dir.path(), "member", &smp);
    let joined = member.join(&link, "Member").unwrap();
    wait_ready(&member, 60);
    let channels: Vec<_> = joined.channels().iter().map(|c| c.id()).collect();
    assert_eq!(channels.len(), 3, "three text channels");

    let secs: u64 = std::env::var("ZAUN_SOAK_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(360);
    let plan = net::plan(secs * 1000);
    let mut tally = Tally::new(channels.clone());
    let start = owner.now_ms();
    let mut next_post = start;
    let mut step = 0;
    let mut member_stats = zaun_client::SyncStats::default();
    let mut member = Some(member);
    let (mut member_quiet, mut all_quiet) = (false, false);
    let drain = |tally: &mut Tally, owner: &Client, member: &Option<Client>| {
        tally.drain(owner, Side::Owner);
        if let Some(m) = member {
            tally.drain(m, Side::Member);
        }
    };
    while owner.now_ms() < start + secs * 1000 {
        let t = owner.now_ms() - start;
        while step < plan.len() && plan[step].0 <= t {
            match plan[step].1 {
                Step::Net(p) => {
                    net::apply(p);
                    // Back from an outage: what a platform's connectivity callback says.
                    // `ZAUN_SOAK_NO_NETWORK_CHANGED` leaves it out, to compare.
                    let told = std::env::var_os("ZAUN_SOAK_NO_NETWORK_CHANGED").is_none();
                    if told && tally.in_outage() && p != Profile::Outage {
                        let _ = owner.network_changed();
                        if let Some(m) = &member {
                            let _ = m.network_changed();
                        }
                    }
                    tally.net(owner.now_ms(), p);
                }
                Step::RestartMember | Step::StopMember => {
                    if plan[step].1 == Step::StopMember {
                        tally.member_down(owner.now_ms());
                    }
                    if let Some(m) = member.take() {
                        member_stats = add(member_stats, m.sync_stats());
                        m.close();
                    }
                    if plan[step].1 == Step::RestartMember {
                        member = Some(client(dir.path(), "member", &smp));
                    }
                }
                Step::StartMember => member = Some(client(dir.path(), "member", &smp)),
                Step::MemberQuiet => member_quiet = true,
                Step::AllQuiet => all_quiet = true,
                Step::StopHost => {
                    if let Some(h) = host.take() {
                        h.stop();
                    }
                }
                Step::StartHost => {
                    host = Some(Host::start(config.clone()).unwrap());
                    tally.host_back(owner.now_ms());
                }
            }
            step += 1;
        }
        if owner.now_ms() >= next_post {
            next_post += 1_500;
            let owners_turn = tally.turn().is_multiple_of(2);
            if !all_quiet && owners_turn {
                tally.post(&owner, community.id(), Side::Owner, owner.now_ms());
            } else if let Some(m) = member.as_ref().filter(|_| !all_quiet && !member_quiet) {
                tally.post(m, community.id(), Side::Member, owner.now_ms());
            }
            tally.next_turn();
        }
        drain(&mut tally, &owner, &member);
        std::thread::sleep(Duration::from_millis(20));
    }
    net::apply(Profile::Clean);
    tally.net(owner.now_ms(), Profile::Clean);
    let member = Some(member.unwrap_or_else(|| client(dir.path(), "member", &smp)));
    let settle_ms = std::env::var("ZAUN_SOAK_SETTLE_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map_or(240_000, |s| s * 1000);
    let settle = owner.now_ms() + settle_ms;
    while owner.now_ms() < settle && !tally.all_delivered() {
        drain(&mut tally, &owner, &member);
        std::thread::sleep(Duration::from_millis(20));
    }
    let Some(member) = member else { unreachable!() };
    let stats = [owner.sync_stats(), add(member_stats, member.sync_stats())];
    let summary = tally.summary(&stats);
    println!("{summary}");
    if let Ok(path) = std::env::var("SOAK_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{summary}").unwrap();
    }
    owner.close();
    member.close();
    if let Some(h) = host {
        h.stop();
    }
    tally.assert_clean();
}

fn add(a: zaun_client::SyncStats, b: zaun_client::SyncStats) -> zaun_client::SyncStats {
    zaun_client::SyncStats {
        messages_out: a.messages_out + b.messages_out,
        frames_out: a.frames_out + b.frames_out,
        frames_in: a.frames_in + b.frames_in,
        resends: a.resends + b.resends,
        acks: a.acks + b.acks,
        resumes: a.resumes + b.resumes,
        gaps: a.gaps + b.gaps,
    }
}
