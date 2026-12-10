//! This client's mirror of the host's member budgets (GCRA, as the host counts them): what it
//! sends is charged here first, so it waits instead of being refused.

use serde_json::{Map, Value};
use zaun_community_protocol::envelope::RateCategory;

use super::budget::{Budget, PACED, parse, slot};
use super::kind::Lane;

/// The share of the `commands` budget background reading leaves free for user actions.
pub(crate) const RESERVE_PCT: u64 = 25;

/// What one command costs: one `commands` token, one of its category, and `mentions` tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cost {
    pub(crate) category: Option<RateCategory>,
    pub(crate) mentions: u64,
    pub(crate) lane: Lane,
}

/// How long a pace learned from a refusal lasts without another.
pub(crate) const LEARNED_MS: u64 = 60_000;
/// The slowest pace learned: one command per this many ms (the slowest budget an ordinary
/// host has, `profile` at 5 a minute, is one per 12 s).
pub(crate) const LEARNED_MAX_MS: u64 = 15_000;

/// One budget's theoretical arrival time (GCRA): it allows `n` more tokens at `now` when
/// `max(tat, now) + n × interval − now ≤ window`.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    budget: Budget,
    tat: u64,
    /// For a pace learned from refusals (a host that advertises no budget), when it lapses.
    learned_until: Option<u64>,
}

impl Bucket {
    fn interval(&self) -> u64 {
        (self.budget.window_ms / self.budget.cap).max(1)
    }

    /// When `n` tokens are there, `now` at the earliest.
    fn ready_at(&self, n: u64, now: u64) -> u64 {
        let n = n.min(self.budget.cap);
        let end = self
            .tat
            .max(now)
            .saturating_add(n.saturating_mul(self.interval()));
        end.saturating_sub(self.budget.window_ms).max(now)
    }

    fn take(&mut self, n: u64, now: u64) {
        let n = n.min(self.budget.cap);
        self.tat = self
            .tat
            .max(now)
            .saturating_add(n.saturating_mul(self.interval()));
    }
}

/// A community's budgets as last advertised. Fixed size: one slot per paced category.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pacer {
    buckets: [Option<Bucket>; PACED.len()],
}

impl Pacer {
    /// Takes the budgets of a welcome's `limits`; a budget that did not change keeps what it
    /// counted, a new or changed one starts full, and one no longer given is dropped.
    pub(crate) fn configure(&mut self, limits: &Map<String, Value>) {
        for (slot, budget) in self.buckets.iter_mut().zip(parse(limits)) {
            *slot = match (budget, slot.take()) {
                (None, _) => None,
                (Some(b), Some(old)) if old.budget == b => Some(old),
                (Some(budget), _) => Some(Bucket {
                    budget,
                    tat: 0,
                    learned_until: None,
                }),
            };
        }
    }

    /// The host refused a command of budget `c` for `retry_after` ms at `now`. Where it
    /// advertised no such budget, a pace is learned for [`LEARNED_MS`] after the last
    /// refusal: one command per the wait it said, doubled by each refusal while learned (a
    /// GCRA host's wait is at most its interval, so a pace that is still refused is too fast),
    /// so what follows is spaced out instead of being refused in turn. The refused
    /// command itself is resent by the session when the wait ends and takes that turn, so the
    /// next one goes a learned interval after it.
    pub(crate) fn learn(&mut self, c: RateCategory, retry_after: u64, now: u64) {
        let Some(i) = slot(c) else {
            return;
        };
        let wait = retry_after.clamp(1, LEARNED_MAX_MS);
        let window_ms = match self.buckets[i] {
            Some(b) if b.learned_until.is_none() => return,
            Some(b) if b.learned_until.is_some_and(|t| t > now) => b
                .budget
                .window_ms
                .saturating_mul(2)
                .max(wait)
                .min(LEARNED_MAX_MS),
            Some(_) | None => wait,
        };
        self.buckets[i] = Some(Bucket {
            budget: Budget { cap: 1, window_ms },
            tat: now.saturating_add(wait).saturating_add(window_ms),
            learned_until: Some(now.saturating_add(LEARNED_MS)),
        });
    }

    /// The bucket in slot `i` while it counts at `now`.
    fn live(&self, i: usize, now: u64) -> Option<Bucket> {
        self.buckets[i].filter(|b| b.learned_until.is_none_or(|t| t > now))
    }

    /// The charges of `cost`: (slot, tokens, tokens that must be left over).
    fn charges(&self, cost: Cost) -> [(Option<usize>, u64, u64); 3] {
        let commands = slot(RateCategory::Commands);
        let reserve = match cost.lane {
            Lane::User => 0,
            Lane::Background => commands
                .and_then(|i| self.buckets[i])
                .map_or(0, |b| b.budget.cap.saturating_mul(RESERVE_PCT) / 100),
        };
        let mentions = (cost.mentions > 0)
            .then(|| slot(RateCategory::Mentions))
            .flatten();
        [
            (commands, 1, reserve),
            (cost.category.and_then(slot), 1, 0),
            (mentions, cost.mentions, 0),
        ]
    }

    /// When `cost` can go without the host refusing it, `now` at the earliest.
    pub(crate) fn ready_at(&self, cost: Cost, now: u64) -> u64 {
        self.charges(cost)
            .iter()
            .filter_map(|(i, n, keep)| {
                let b = self.live((*i)?, now)?;
                Some(b.ready_at(n.saturating_add(*keep), now))
            })
            .fold(now, u64::max)
    }

    /// Counts `cost` as sent at `now`.
    pub(crate) fn take(&mut self, cost: Cost, now: u64) {
        for (i, n, _) in self.charges(cost) {
            let Some(i) = i.filter(|i| self.live(*i, now).is_some()) else {
                continue;
            };
            if let Some(b) = self.buckets[i].as_mut() {
                b.take(n, now);
            }
        }
    }
}
