//! Posts on their way (the outbox): each is stored before it leaves and stays until the host
//! accepts it, so a lost connection, a restart of the app or of the host loses none and sends
//! none twice: every send carries the same `request_id`, which the host's idempotency record
//! answers (specification §7.3).

use serde::{Deserialize, Serialize};
use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::ids::{ChannelId, CommunityId, ExpressionId, MessageId};

/// A post in the outbox, as the application shows it: its text, the message it answers, who
/// it mentions and its stickers. A post with files or pictures does not go through the
/// outbox (they are uploaded first, from bytes the outbox does not keep).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxEntry {
    /// The number `MessageSent` and the failure name it by.
    pub pending: u64,
    /// Where it goes.
    pub community: CommunityId,
    /// Its channel.
    pub channel: ChannelId,
    /// Its text.
    pub content: String,
    /// The message it answers, if any.
    #[serde(default)]
    pub reply_to: Option<MessageId>,
    /// Who it mentions, as asked (the host may drop some).
    #[serde(default)]
    pub mentions: Mentions,
    /// Its stickers (specification §8.16), in order.
    #[serde(default)]
    pub stickers: Vec<ExpressionId>,
    /// When it was posted here, ms since the Unix epoch.
    pub created_at: u64,
    /// Where it is.
    pub state: OutboxState,
}

/// Where a post in the outbox is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OutboxState {
    /// On its way; sent again until the host answers. After a refusal for now (`RATE_LIMITED`,
    /// `BUSY`, `SLOWMODE_ACTIVE`) `error` names it and `retry_at` (ms since the epoch) says
    /// when it goes again. While a rate limit or slowmode holds it back (refused by the host,
    /// or paced by this client so it is not), `hold` says which and until when.
    Sending {
        /// When it is sent again after a refusal for now.
        retry_at: Option<u64>,
        /// The code of that refusal.
        error: Option<String>,
        /// The rate limit holding it back, if any.
        #[serde(default)]
        hold: Option<crate::rate::RateHold>,
    },
    /// The host refused it for good, or nobody answered for a day (after which the host may
    /// have forgotten it). It stays until the application retries it (as a new post) or
    /// discards it.
    Failed {
        /// Why.
        error: String,
    },
}

/// A JS-safe random number for a new post (below 2⁵³), unique across restarts.
pub(crate) fn new_pending() -> u64 {
    let mut bytes = [0u8; 8];
    let _ = zaun_community_protocol::ids::fill_random(&mut bytes);
    (u64::from_le_bytes(bytes) & ((1 << 53) - 1)).max(1)
}
