//! Commands waiting in the client for a hold or the pacer: user actions first, each group in
//! the order asked, background reading behind them.

use std::collections::VecDeque;

use zaun_community_protocol::envelope::RateCategory;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::kind::Lane;

/// One waiting command and what orders it.
#[derive(Debug)]
pub(crate) struct Waiting<T> {
    pub(crate) community: CommunityId,
    pub(crate) category: Option<RateCategory>,
    pub(crate) channel: Option<ChannelId>,
    /// A new message (slowmode holds those, and nothing else, back).
    pub(crate) new_message: bool,
    /// Not before this, even once nothing holds it (the spread after a hold or a reconnect).
    pub(crate) not_before: u64,
    /// When it was queued: it is answered with its hold's refusal if it waits too long.
    pub(crate) queued: u64,
    pub(crate) item: T,
}

impl<T> Waiting<T> {
    /// Whether it orders with `other`: same community, budget, channel and new message or
    /// not. Only these keep their order; others overtake each other freely (a channel's
    /// slowmode holds no other channel, nor an edit).
    fn group(&self, other: &Self) -> bool {
        self.key() == other.key()
    }

    fn key(&self) -> (CommunityId, Option<RateCategory>, Option<ChannelId>, bool) {
        (
            self.community,
            self.category,
            self.channel,
            self.new_message,
        )
    }
}

/// What [`Queue::take`]'s judge says of a waiting command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Send it now.
    Go,
    /// Not yet: it and the rest of its group wait.
    Wait,
}

/// Commands waiting, per lane. Eviction: each leaves when sent ([`Queue::take`]), when it has
/// waited too long ([`Queue::overdue`], answered with its refusal), or with its community
/// ([`Queue::drain_community`]).
#[derive(Debug)]
pub(crate) struct Queue<T> {
    user: VecDeque<Waiting<T>>,
    background: VecDeque<Waiting<T>>,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            user: VecDeque::new(),
            background: VecDeque::new(),
        }
    }
}

impl<T> Queue<T> {
    fn lane_mut(&mut self, lane: Lane) -> &mut VecDeque<Waiting<T>> {
        match lane {
            Lane::User => &mut self.user,
            Lane::Background => &mut self.background,
        }
    }

    /// Queues `w` behind its lane.
    pub(crate) fn push(&mut self, lane: Lane, w: Waiting<T>) {
        self.lane_mut(lane).push_back(w);
    }

    /// Whether something of `probe`'s group waits in `lane`: a new command of that group goes
    /// behind it.
    pub(crate) fn waits<U>(&self, lane: Lane, probe: &Waiting<U>) -> bool {
        let q = match lane {
            Lane::User => &self.user,
            Lane::Background => &self.background,
        };
        q.iter().any(|w| w.key() == probe.key())
    }

    /// Whether nothing waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.user.is_empty() && self.background.is_empty()
    }

    /// Takes out what `judge` lets go at `now`, user actions first; the first of a group that
    /// must wait keeps the rest of its group behind it. The judge may charge what it lets go.
    pub(crate) fn take(
        &mut self,
        now: u64,
        mut judge: impl FnMut(Lane, &Waiting<T>) -> Verdict,
    ) -> Vec<Waiting<T>> {
        let mut out = Vec::new();
        for lane in [Lane::User, Lane::Background] {
            let q = self.lane_mut(lane);
            let mut kept: VecDeque<Waiting<T>> = VecDeque::with_capacity(q.len());
            while let Some(w) = q.pop_front() {
                let behind = kept.iter().any(|k| k.group(&w));
                if behind || w.not_before > now || judge(lane, &w) == Verdict::Wait {
                    kept.push_back(w);
                } else {
                    out.push(w);
                }
            }
            *q = kept;
        }
        out
    }

    /// Takes out what was queued before `before`.
    pub(crate) fn overdue(&mut self, before: u64) -> Vec<Waiting<T>> {
        self.take_where(|w| w.queued < before)
    }

    /// Takes out everything of `community`.
    pub(crate) fn drain_community(&mut self, community: CommunityId) -> Vec<Waiting<T>> {
        self.take_where(|w| w.community == community)
    }

    /// Puts off everything of `community` with `at` (a spread per command and lane).
    pub(crate) fn defer(&mut self, community: CommunityId, mut at: impl FnMut(Lane) -> u64) {
        for lane in [Lane::User, Lane::Background] {
            for w in self.lane_mut(lane).iter_mut() {
                if w.community == community {
                    w.not_before = w.not_before.max(at(lane));
                }
            }
        }
    }

    fn take_where(&mut self, pred: impl Fn(&Waiting<T>) -> bool) -> Vec<Waiting<T>> {
        let mut out = Vec::new();
        for lane in [Lane::User, Lane::Background] {
            let q = self.lane_mut(lane);
            let (gone, kept): (VecDeque<_>, VecDeque<_>) =
                std::mem::take(q).into_iter().partition(|w| pred(w));
            *q = kept;
            out.extend(gone);
        }
        out
    }
}
