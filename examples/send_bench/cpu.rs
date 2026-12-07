//! CPU time and I/O from `/proc`: the process (user and kernel), each thread name's share, its write calls and bytes, and the relay's and the peers' CPU.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

/// The peers' process, when they run in one of their own.
pub static PEERS_PID: OnceLock<u32> = OnceLock::new();

/// Linux's `USER_HZ`.
const TICK_US: u64 = 10_000;

/// The name between the parentheses of a `stat` line, and its utime and stime in µs.
fn parse(stat: &str) -> Option<(String, u64, u64)> {
    let (head, rest) = stat.rsplit_once(") ")?;
    let name = head.split_once(" (")?.1.to_owned();
    let f: Vec<&str> = rest.split(' ').collect();
    let us = |i: usize| f.get(i)?.parse::<u64>().ok().map(|t| t * TICK_US);
    Some((name, us(11)?, us(12)?))
}

fn read(path: &str) -> (u64, u64) {
    let stat = std::fs::read_to_string(path).unwrap_or_default();
    parse(&stat).map_or((0, 0), |(_, u, s)| (u, s))
}

/// `syscw` (write calls), `wchar` (bytes passed to them) and `write_bytes` (bytes sent to the
/// block layer, counted at writeback) of `/proc/self/io`.
fn io() -> (u64, u64, u64) {
    let text = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.trim().parse().ok())
            .unwrap_or(0)
    };
    (field("syscw:"), field("wchar:"), field("write_bytes:"))
}

pub struct Snapshot {
    user: u64,
    sys: u64,
    relay: u64,
    peers: u64,
    io: (u64, u64, u64),
    /// (name, tid) to user and kernel µs; a thread that ended by the next snapshot drops out.
    threads: BTreeMap<(String, u32), (u64, u64)>,
}

impl Snapshot {
    pub fn take() -> Self {
        let (user, sys) = read("/proc/self/stat");
        let relay = std::env::var("BENCH_RELAY_PID")
            .map(|pid| read(&format!("/proc/{pid}/stat")))
            .map_or(0, |(u, s)| u + s);
        let peers = PEERS_PID
            .get()
            .map(|pid| read(&format!("/proc/{pid}/stat")))
            .map_or(0, |(u, s)| u + s);
        let mut threads = BTreeMap::new();
        for e in std::fs::read_dir("/proc/self/task")
            .into_iter()
            .flatten()
            .flatten()
        {
            let tid = e.file_name().to_string_lossy().parse().unwrap_or(0);
            let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
            if let Some((name, u, s)) = parse(&stat) {
                threads.insert((name, tid), (u, s));
            }
        }
        Self {
            user,
            sys,
            relay,
            peers,
            io: io(),
            threads,
        }
    }
}

pub fn report(what: &str, msgs: usize, wall: Duration, a: &Snapshot, b: &Snapshot) {
    let (user, sys) = (b.user - a.user, b.sys - a.sys);
    let (cpu, secs, n) = ((user + sys) as f64, wall.as_secs_f64(), msgs as f64);
    println!(
        "{what}: {msgs} msgs, wall {secs:.3} s, {:.0} msg/s, cpu {:.3} s (user {:.3}, kernel {:.3}), {:.0} cpu-us/msg; relay cpu {:.3} s",
        n / secs,
        cpu / 1e6,
        user as f64 / 1e6,
        sys as f64 / 1e6,
        cpu / n,
        (b.relay - a.relay) as f64 / 1e6
    );
    let (calls, chars, disk) = (b.io.0 - a.io.0, b.io.1 - a.io.1, b.io.2 - a.io.2);
    println!(
        "  io: {:.1} write calls/msg, {:.1} KB written/msg ({:.1} KB to disk); peers cpu {:.3} s",
        calls as f64 / n,
        chars as f64 / 1024.0 / n,
        disk as f64 / 1024.0 / n,
        (b.peers - a.peers) as f64 / 1e6
    );
    let mut by_name: BTreeMap<&str, (u64, u64, usize)> = BTreeMap::new();
    for ((name, tid), (u, s)) in &b.threads {
        let (wu, ws) = a
            .threads
            .get(&(name.clone(), *tid))
            .copied()
            .unwrap_or((0, 0));
        let e = by_name.entry(name).or_default();
        e.0 += u.saturating_sub(wu);
        e.1 += s.saturating_sub(ws);
        e.2 += 1;
    }
    for (name, (u, s, count)) in by_name.into_iter().filter(|(_, (u, s, _))| u + s > 0) {
        let sec = |us: u64| us as f64 / 1e6;
        println!(
            "  {name:<18} x{count:<4} {:>8.3} s (user {:.3}, kernel {:.3})",
            sec(u + s),
            sec(u),
            sec(s)
        );
    }
}
