//! The limiter on its own: holds, pacing, the queue, the spread, and a client against a fake
//! host that rate-limits.

mod holds;
mod host;
mod kind;
mod pacer;
mod queue;
mod spread;

use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::rate::{RateHold, RateReason};

const A: CommunityId = CommunityId::from_bytes([1; 32]);
const B: CommunityId = CommunityId::from_bytes([2; 32]);
const GENERAL: ChannelId = ChannelId::from_bytes([3; 16]);
const RANDOM: ChannelId = ChannelId::from_bytes([4; 16]);

/// A hold of `community` until `until`.
fn hold(
    community: CommunityId,
    scope: RateScope,
    channel: Option<ChannelId>,
    category: Option<RateCategory>,
    reason: Option<RateReason>,
    until: u64,
) -> RateHold {
    RateHold {
        community,
        channel,
        scope,
        category,
        reason,
        until,
        command: "message.send".into(),
        pending: None,
    }
}

/// The welcome limits of the contract's example host, at standing `scale_pct`.
fn welcome(scale_pct: u64) -> serde_json::Map<String, serde_json::Value> {
    let v = serde_json::json!({ "rate": {
        "messages": [120, 60000], "reactions": [60, 60000], "mentions": [200, 60000],
        "attachments": [10, 60000], "history": [30, 60000], "search": [20, 60000],
        "sync": [240, 60000], "profile": [5, 60000], "interactions": [60, 60000],
        "commands": [120, 6000], "scale_pct": scale_pct } });
    let serde_json::Value::Object(m) = v else {
        unreachable!()
    };
    m
}
