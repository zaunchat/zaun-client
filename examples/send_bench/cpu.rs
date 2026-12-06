//! CPU time from `/proc`: the process (user and kernel), each thread name's share, and the relay's.

use std::collections::BTreeMap;
use std::time::Duration;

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

pub struct Snapshot {
    user: u64,
    sys: u64,
    relay: u64,
    /// (name, tid) to user and kernel µs; a thread that ended by the next snapshot drops out.
    threads: BTreeMap<(String, u32), (u64, u64)>,
}

impl Snapshot {
    pub fn take() -> Self {
        let (user, sys) = read("/proc/self/stat");
        let relay = std::env::var("BENCH_RELAY_PID")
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
