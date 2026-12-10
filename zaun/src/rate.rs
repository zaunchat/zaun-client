//! What the client holds back for a rate limit, as the application shows it: the host refused
//! a command for now (`RATE_LIMITED`, `SLOWMODE_ACTIVE`), or this client paces itself under the
//! budgets the host advertised (`limits.rate`) or a channel's slowmode.

use serde::{Deserialize, Serialize};
use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

/// Why a hold is in force, when the host said more than "a budget ran out".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateReason {
    /// The same (or nearly the same) message was sent too often in a minute.
    Duplicate,
    /// The member kept sending before the wait ran out and is cooling down.
    Cooldown,
    /// The host is shedding bulk work (history, search, sync); messages keep going.
    Overload,
    /// The channel's slowmode.
    Slowmode,
}

impl RateReason {
    /// The reason a `RATE_LIMITED` refusal names (`reason`), when it is one of these.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "duplicate" => Some(Self::Duplicate),
            "cooldown" => Some(Self::Cooldown),
            "overload" => Some(Self::Overload),
            "slowmode" => Some(Self::Slowmode),
            _ => None,
        }
    }
}

/// Commands of one kind held back until `until`: nothing it covers is sent before then, and
/// what the application asked for meanwhile waits in the client and goes, in order, after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateHold {
    /// The community.
    pub community: CommunityId,
    /// The channel, for a channel-scope limit, slowmode, or a held post's channel.
    pub channel: Option<ChannelId>,
    /// Whose budget ran out.
    pub scope: RateScope,
    /// The budget (`messages`, `reactions`, …); `None` when the host named none.
    pub category: Option<RateCategory>,
    /// Why, when the host said (or `Slowmode`).
    pub reason: Option<RateReason>,
    /// When it passes, ms since the Unix epoch.
    pub until: u64,
    /// The command refused or held (`"message.send"`, …).
    pub command: String,
    /// The outbox post it holds, if any.
    pub pending: Option<u64>,
}
