//! The soak's schedule: `tc netem` profiles on the namespace's loopback, an app restart and a
//! host restart, at fixed points of a 360 s plan scaled to the run's length.

/// What the loopback does to every packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Clean,
    /// 30 % of packets dropped.
    Loss,
    /// 2 s one way (4 s round trip).
    Slow,
    /// 300 ms ± 100 ms, a quarter of packets reordered.
    Reorder,
    /// Every packet dropped: the network is down.
    Outage,
}

/// One point of the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Net(Profile),
    /// The member's app is killed (mid-send) and started again.
    RestartMember,
    /// The member's app is killed; it starts again at [`Step::StartMember`].
    StopMember,
    StartMember,
    /// The member stops posting and only reads (idle).
    MemberQuiet,
    /// Nobody posts any more: what is missing now stays missing unless the clients repair it.
    AllQuiet,
    StopHost,
    StartHost,
}

/// The plan for a run of `total_ms`: (ms from start, step), in order.
pub fn plan(total_ms: u64) -> Vec<(u64, Step)> {
    use Profile::*;
    use Step::*;
    let base: [(u64, Step); 25] = [
        (0, Net(Clean)),
        (20, Net(Loss)),
        (40, Net(Slow)),
        (55, Net(Reorder)),
        (70, Net(Outage)),
        (85, Net(Clean)),
        (100, RestartMember),
        (100, Net(Loss)),
        (120, Net(Clean)),
        (140, Net(Outage)),
        (155, Net(Reorder)),
        (170, StopHost),
        (170, Net(Clean)),
        (180, StartHost),
        (200, Net(Outage)),
        (260, Net(Loss)),
        (280, Net(Clean)),
        (300, Net(Outage)),
        (310, Net(Clean)),
        // The tail: an idle member through a host restart, then its app down while the owner
        // posts, then quiet, so nothing later repairs what the clients did not.
        (310, MemberQuiet),
        (315, StopHost),
        (320, StartHost),
        (335, StopMember),
        (342, StartMember),
        (345, AllQuiet),
    ];
    // `ZAUN_SOAK_PLAN=early`: only the network part of the first 100 s, three times over, with
    // no restart of the app or the host (a short scenario for the ratchet re-sync hunt).
    if std::env::var("ZAUN_SOAK_PLAN").is_ok_and(|p| p == "early") {
        let early: Vec<(u64, Step)> = base
            .iter()
            .filter(|(s, step)| *s < 100 && matches!(step, Net(_)))
            .copied()
            .collect();
        return (0..3)
            .flat_map(|round| early.iter().map(move |(s, step)| (s + round * 100, *step)))
            .map(|(s, step)| (s * total_ms / 300, step))
            .collect();
    }
    base.iter()
        .map(|(s, step)| (s * total_ms / 360, *step))
        .collect()
}

/// Applies `p` to the loopback, only inside the soak's own network namespace
/// (`ZAUN_SOAK_NETNS=1`, set by `scripts/flaky-net.sh`).
pub fn apply(p: Profile) {
    if std::env::var_os("ZAUN_SOAK_NETNS").is_none() {
        return;
    }
    let netem: &[&str] = match p {
        Profile::Clean => {
            let _ = std::process::Command::new("tc")
                .args(["qdisc", "del", "dev", "lo", "root"])
                .stderr(std::process::Stdio::null())
                .status();
            return;
        }
        Profile::Loss => &["loss", "30%"],
        Profile::Slow => &["delay", "2000ms"],
        Profile::Reorder => &["delay", "300ms", "100ms", "reorder", "25%", "50%"],
        Profile::Outage => &["loss", "100%"],
    };
    let status = std::process::Command::new("tc")
        .args(["qdisc", "replace", "dev", "lo", "root", "netem"])
        .args(netem)
        .status()
        .expect("tc");
    assert!(status.success(), "tc netem {netem:?}");
}
