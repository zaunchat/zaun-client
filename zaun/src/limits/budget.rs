//! The member budgets a host advertises in its welcome (`limits.rate`): `[burst, window_ms]`
//! per category and the bound member's `scale_pct`, which multiplies the content budgets.

use serde_json::{Map, Value};
use zaun_community_protocol::envelope::RateCategory;

/// The categories a welcome may give a budget for, in slot order.
pub(crate) const PACED: [RateCategory; 10] = [
    RateCategory::Commands,
    RateCategory::Messages,
    RateCategory::Reactions,
    RateCategory::Mentions,
    RateCategory::Attachments,
    RateCategory::History,
    RateCategory::Search,
    RateCategory::Sync,
    RateCategory::Profile,
    RateCategory::Interactions,
];

/// The keys of [`PACED`] in `limits.rate`.
const NAMES: [&str; PACED.len()] = [
    "commands",
    "messages",
    "reactions",
    "mentions",
    "attachments",
    "history",
    "search",
    "sync",
    "profile",
    "interactions",
];

/// The share of an advertised budget this client allows itself: other tabs of the same member
/// and clock skew take the rest.
pub(crate) const PACE_PCT: u64 = 90;

/// The slot of `c` in [`PACED`].
pub(crate) fn slot(c: RateCategory) -> Option<usize> {
    PACED.iter().position(|p| *p == c)
}

/// Whether the member's standing scales `c` (the content budgets).
fn scaled(c: RateCategory) -> bool {
    matches!(
        c,
        RateCategory::Messages
            | RateCategory::Reactions
            | RateCategory::Mentions
            | RateCategory::Attachments
            | RateCategory::Profile
            | RateCategory::Interactions
    )
}

/// One budget as this client paces it: `cap` per `window_ms`, refilled evenly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    pub(crate) cap: u64,
    pub(crate) window_ms: u64,
}

/// The budgets of `limits` (a welcome's limits map), at [`PACE_PCT`] of the scaled burst; a
/// slot the host gave none for (or an older host without `rate`) is `None`, never paced.
pub(crate) fn parse(limits: &Map<String, Value>) -> [Option<Budget>; PACED.len()] {
    let mut out = [None; PACED.len()];
    let Some(rate) = limits.get("rate").and_then(Value::as_object) else {
        return out;
    };
    let scale = rate
        .get("scale_pct")
        .and_then(Value::as_u64)
        .filter(|s| *s > 0)
        .unwrap_or(100);
    for (i, (c, name)) in PACED.iter().zip(NAMES).enumerate() {
        let Some([burst, window]) = rate.get(name).and_then(pair) else {
            continue;
        };
        let burst = if scaled(*c) {
            burst.saturating_mul(scale) / 100
        } else {
            burst
        };
        let cap = (burst.saturating_mul(PACE_PCT) / 100).max(1);
        if window > 0 {
            out[i] = Some(Budget {
                cap,
                window_ms: window,
            });
        }
    }
    out
}

/// `[burst, window_ms]` as two whole numbers.
fn pair(v: &Value) -> Option<[u64; 2]> {
    let a = v.as_array()?;
    match a.as_slice() {
        [b, w] => Some([b.as_u64()?, w.as_u64()?]),
        _ => None,
    }
}
