//! What the soak sent and what arrived: delivery, duplicates, order, outcomes, recovery after
//! each outage and delivery latency.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::time::Duration;

use zaun_client::protocol::ids::{ChannelId, CommunityId, MessageId};
use zaun_client::{Client, Event, SyncStats};

use super::net::Profile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Owner,
    Member,
}

impl Side {
    const fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
        }
    }

    const fn other(self) -> Self {
        match self {
            Self::Owner => Self::Member,
            Self::Member => Self::Owner,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Pending,
    Sent,
    Failed(String),
    Refused(String),
}

#[derive(Debug)]
struct Post {
    t_send: u64,
    state: State,
    t_recv: Option<u64>,
    ids: HashSet<MessageId>,
}

pub struct Tally {
    channels: Vec<ChannelId>,
    posts: Vec<Post>,
    by_tag: HashMap<String, usize>,
    by_pending: HashMap<u64, usize>,
    last_seq: HashMap<(Side, ChannelId), u64>,
    seen: HashSet<(Side, MessageId)>,
    dup: u64,
    order: u64,
    outages: Vec<(u64, u64)>,
    open: Option<u64>,
    turn: usize,
    /// The last host restart and the member's app going down after it (the idle stretch).
    host_back: Option<u64>,
    member_down: Option<u64>,
}

impl Tally {
    pub fn new(channels: Vec<ChannelId>) -> Self {
        Self {
            channels,
            posts: Vec::new(),
            by_tag: HashMap::new(),
            by_pending: HashMap::new(),
            last_seq: HashMap::new(),
            seen: HashSet::new(),
            dup: 0,
            order: 0,
            outages: Vec::new(),
            open: None,
            turn: 0,
            host_back: None,
            member_down: None,
        }
    }

    /// The host came back at `now`.
    pub fn host_back(&mut self, now: u64) {
        self.host_back = Some(now);
    }

    /// The member's app went down at `now`.
    pub fn member_down(&mut self, now: u64) {
        self.member_down = Some(now);
    }

    /// The posts made between the host coming back and the member going down, which the
    /// idle member can only hear if it noticed the host restarted: how many there were, how
    /// many reached it before it went down, and the slowest of those (ms).
    fn idle_through_restart(&self) -> (usize, usize, u64) {
        let (Some(from), Some(to)) = (self.host_back, self.member_down) else {
            return (0, 0, 0);
        };
        let during: Vec<&Post> = self
            .posts
            .iter()
            .filter(|p| p.t_send >= from && p.t_send < to)
            .collect();
        let heard: Vec<u64> = during
            .iter()
            .filter_map(|p| p.t_recv.filter(|r| *r < to).map(|r| r - p.t_send))
            .collect();
        (
            during.len(),
            heard.len(),
            heard.iter().copied().max().unwrap_or(0),
        )
    }

    /// Whether the network is down now.
    pub fn in_outage(&self) -> bool {
        self.open.is_some()
    }

    /// Whose turn to post it is: the owner's when even.
    pub fn turn(&self) -> usize {
        self.turn
    }

    pub fn next_turn(&mut self) {
        self.turn += 1;
    }

    /// The network turned to `p` at `now`.
    pub fn net(&mut self, now: u64, p: Profile) {
        match (p, self.open) {
            (Profile::Outage, None) => self.open = Some(now),
            (Profile::Outage, Some(_)) => {}
            (_, Some(start)) => {
                self.outages.push((start, now));
                self.open = None;
            }
            (_, None) => {}
        }
    }

    /// `side` posts its next message on `client`.
    pub fn post(&mut self, client: &Client, community: CommunityId, side: Side, now: u64) {
        let n = self.posts.len();
        let tag = format!("soak {} {n}", side.name());
        let channel = self.channels[(n / 2) % self.channels.len()];
        let state = match client
            .community(community)
            .channel(channel)
            .send_pending(tag.as_str())
        {
            Ok(p) => {
                self.by_pending.insert(p.pending, n);
                State::Pending
            }
            Err(e) => State::Refused(e.to_string()),
        };
        self.by_tag.insert(tag, n);
        self.posts.push(Post {
            t_send: now,
            state,
            t_recv: None,
            ids: HashSet::new(),
        });
    }

    /// Takes every event `client` (of `side`) has now.
    pub fn drain(&mut self, client: &Client, side: Side) {
        let prefix = format!("soak {} ", side.other().name());
        while let Some(e) = client.next_event(Duration::ZERO) {
            match e {
                Event::MessageCreate(m) if m.content().starts_with(&prefix) => {
                    let Some(&i) = self.by_tag.get(m.content()) else {
                        continue;
                    };
                    if !self.seen.insert((side, m.id())) {
                        self.dup += 1;
                        continue;
                    }
                    let post = &mut self.posts[i];
                    if !post.ids.insert(m.id()) || post.ids.len() > 1 {
                        self.dup += 1;
                    }
                    post.t_recv.get_or_insert(client.now_ms());
                    let key = (side, m.channel().id());
                    let last = self.last_seq.entry(key).or_insert(0);
                    if m.sequence() <= *last {
                        self.order += 1;
                    }
                    *last = (*last).max(m.sequence());
                }
                Event::MessageSent { pending, .. } => self.settle(pending, State::Sent),
                Event::MessageSendFailed { pending, error, .. } => {
                    self.settle(pending, State::Failed(error));
                }
                _ => {}
            }
        }
    }

    fn settle(&mut self, pending: u64, state: State) {
        if let Some(&i) = self.by_pending.get(&pending)
            && self.posts[i].state == State::Pending
        {
            self.posts[i].state = state;
        }
    }

    fn waiting(p: &Post) -> bool {
        p.t_recv.is_none() && matches!(p.state, State::Pending | State::Sent)
    }

    pub fn all_delivered(&self) -> bool {
        !self.posts.iter().any(Self::waiting)
    }

    fn missing(&self) -> usize {
        self.posts.iter().filter(|p| p.t_recv.is_none()).count()
    }

    fn count(&self, f: impl Fn(&State) -> bool) -> usize {
        self.posts.iter().filter(|p| f(&p.state)).count()
    }

    /// Per outage, how long after it ended the last post made during it arrived (`None`: one
    /// never did, or none was made).
    fn recoveries(&self) -> Vec<Option<u64>> {
        self.outages
            .iter()
            .map(|(start, end)| {
                let during: Vec<&Post> = self
                    .posts
                    .iter()
                    .filter(|p| p.t_send >= *start && p.t_send <= *end)
                    .collect();
                if during.is_empty() || during.iter().any(|p| p.t_recv.is_none()) {
                    return None;
                }
                during
                    .iter()
                    .filter_map(|p| p.t_recv)
                    .max()
                    .map(|r| r.saturating_sub(*end))
            })
            .collect()
    }

    pub fn summary(&self, stats: &[SyncStats]) -> String {
        let mut lat: Vec<u64> = self
            .posts
            .iter()
            .filter_map(|p| p.t_recv.map(|r| r - p.t_send))
            .collect();
        lat.sort_unstable();
        let pct = |q: usize| {
            lat.get(lat.len().saturating_sub(1) * q / 100)
                .copied()
                .unwrap_or(0)
        };
        let asked = self.posts.len().max(1) as f64;
        let msgs: u64 = stats.iter().map(|s| s.messages_out).sum();
        let frames_in: u64 = stats.iter().map(|s| s.frames_in).sum();
        let resends: u64 = stats.iter().map(|s| s.resends).sum();
        let resumes: u64 = stats.iter().map(|s| s.resumes).sum();
        let rec = self.recoveries();
        let (idle_posts, idle_heard, idle_max) = self.idle_through_restart();
        let mut out = String::new();
        let _ = write!(
            out,
            "SOAK asked={} missing={} dup={} order={} refused={} failed={} \
             latency_p50_ms={} latency_p95_ms={} recovery_ms={:?} msgs_out_per_post={:.2} \
             frames_in_per_post={:.2} resends={resends} resumes={resumes} \
             idle_after_host_restart={idle_heard}/{idle_posts}_heard_max_ms={idle_max}",
            self.posts.len(),
            self.missing(),
            self.dup,
            self.order,
            self.count(|s| matches!(s, State::Refused(_))),
            self.count(|s| matches!(s, State::Failed(_))),
            pct(50),
            pct(95),
            rec,
            msgs as f64 / asked,
            frames_in as f64 / asked,
        );
        let reasons: HashSet<String> = self
            .posts
            .iter()
            .filter_map(|p| match &p.state {
                State::Refused(e) | State::Failed(e) => Some(e.clone()),
                State::Pending | State::Sent => None,
            })
            .collect();
        if !reasons.is_empty() {
            let _ = write!(out, " reasons={reasons:?}");
        }
        out
    }

    pub fn assert_clean(&self) {
        assert_eq!(self.dup, 0, "duplicates");
        assert_eq!(self.order, 0, "out of order");
        assert_eq!(
            self.count(|s| matches!(s, State::Refused(_))),
            0,
            "refused posts"
        );
        assert_eq!(
            self.count(|s| matches!(s, State::Failed(_))),
            0,
            "failed posts"
        );
        assert_eq!(self.missing(), 0, "posts never delivered (a stuck member)");
    }
}
