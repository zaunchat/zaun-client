//! The limiter against a fake host that rate-limits as zaun-host does (GCRA per budget): a
//! client pacing under the advertised budgets is never refused, and one facing a host that
//! advertises nothing honours each refusal, holds what follows, and loses and repeats nothing.

use zaun_community_protocol::envelope::{RateCategory as K, RateScope};

use super::{A, hold, welcome};
use crate::limits::holds::{Holds, Target};
use crate::limits::kind::Lane;
use crate::limits::pacer::{Cost, Pacer};
use crate::limits::queue::{Queue, Verdict, Waiting};
use crate::limits::spread::jittered;

/// The host's budget: `burst` per `window` ms, refilled evenly.
struct HostBucket {
    tat: u64,
    interval: u64,
    window: u64,
}

impl HostBucket {
    fn new(burst: u64, window: u64) -> Self {
        Self {
            tat: 0,
            interval: window / burst,
            window,
        }
    }

    /// `Ok` when allowed (and counted), else the `retry_after_ms` the host says.
    fn charge(&mut self, now: u64) -> Result<(), u64> {
        let end = self.tat.max(now) + self.interval;
        if end - now <= self.window {
            self.tat = end;
            return Ok(());
        }
        Err(end - self.window - now)
    }
}

const TICK: u64 = 100;
const POSTS: u32 = 300;
const SEND: Target<'static> = Target {
    community: A,
    channel: None,
    kind: "message.send",
    category: Some(K::Messages),
};
const COST: Cost = Cost {
    category: Some(K::Messages),
    mentions: 0,
    lane: Lane::User,
};

/// The client (as the driver keeps it) and the host it talks to; the host answers at once.
struct Sim {
    pacer: Pacer,
    host: HostBucket,
    holds: Holds,
    /// What the session resends itself after a refusal: (post, when).
    resend: Vec<(u32, u64)>,
    accepted: Vec<u32>,
    refused: u32,
}

impl Sim {
    fn allowed(&self, now: u64) -> bool {
        self.holds.blocking(&SEND, now).is_none() && self.pacer.ready_at(COST, now) <= now
    }

    fn send(&mut self, post: u32, now: u64) {
        assert!(
            self.holds.blocking(&SEND, now).is_none(),
            "nothing goes while held"
        );
        match self.host.charge(now) {
            Ok(()) => self.accepted.push(post),
            Err(wait) => {
                self.refused += 1;
                let until = now + wait;
                let h = hold(A, RateScope::Member, None, Some(K::Messages), None, until);
                self.holds.record(h);
                self.pacer.learn(K::Messages, wait, now);
                self.resend.push((post, until));
            }
        }
    }
}

/// Runs a member who asks for `POSTS` posts, ten per tick, against `host`, with the client's
/// `pacer`; returns the posts the host accepted, in order, and how many it refused.
fn run(pacer: Pacer, host: HostBucket) -> (Vec<u32>, u32) {
    let mut sim = Sim {
        pacer,
        host,
        holds: Holds::default(),
        resend: Vec::new(),
        accepted: Vec::new(),
        refused: 0,
    };
    let mut queue: Queue<u32> = Queue::default();
    let (mut asked, mut now) = (0, 1_000);
    while sim.accepted.len() < POSTS as usize {
        assert!(now < 3_600_000, "everything goes within the hour");
        sim.holds.expire(now);
        // The session's own resends first: they are the oldest.
        let due: Vec<u32> = sim
            .resend
            .iter()
            .filter(|r| r.1 <= now)
            .map(|r| r.0)
            .collect();
        sim.resend.retain(|r| r.1 > now);
        for post in due {
            sim.send(post, now);
        }
        queue.take(now, |_, w| {
            if !sim.resend.is_empty() || !sim.allowed(now) {
                return Verdict::Wait;
            }
            sim.pacer.take(COST, now);
            sim.send(w.item, now);
            Verdict::Go
        });
        for _ in 0..10 {
            if asked == POSTS {
                break;
            }
            let mut w = Waiting {
                community: A,
                category: Some(K::Messages),
                channel: None,
                new_message: true,
                not_before: now,
                queued: now,
                item: asked,
            };
            let behind = queue.waits(Lane::User, &w) || !sim.resend.is_empty();
            if sim.allowed(now) && !behind {
                sim.pacer.take(COST, now);
                sim.send(asked, now);
            } else {
                let held = sim.holds.blocking(&SEND, now).map(|h| h.until);
                let until = held.unwrap_or_else(|| sim.pacer.ready_at(COST, now));
                w.not_before = jittered(until.max(now), Lane::User);
                queue.push(Lane::User, w);
            }
            asked += 1;
        }
        now += TICK;
    }
    (sim.accepted, sim.refused)
}

#[test]
fn a_client_pacing_under_the_advertised_budgets_is_never_refused() {
    let mut pacer = Pacer::default();
    pacer.configure(&welcome(100));
    let (accepted, refused) = run(pacer, HostBucket::new(120, 60_000));
    assert_eq!(refused, 0);
    assert_eq!(
        accepted,
        (0..POSTS).collect::<Vec<_>>(),
        "all, in order, once"
    );
}

#[test]
fn against_a_host_that_advertises_nothing_each_refusal_is_honoured_and_nothing_is_lost_or_sent_twice()
 {
    let (accepted, refused) = run(Pacer::default(), HostBucket::new(20, 10_000));
    assert_eq!(
        accepted,
        (0..POSTS).collect::<Vec<_>>(),
        "all, in order, once"
    );
    // A few refusals while the pace is learned, not one per post beyond the burst: what
    // follows waits in the client instead of being sent into a refusal.
    assert!(refused <= 8, "{refused} refusals for {POSTS} posts");
}
