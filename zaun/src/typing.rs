//! Who is typing in a channel (`signal.typing`, specification §10.5): named, or only how many.

use serde::Serialize;
use zaun_community_protocol::event::TypingSignal;
use zaun_community_protocol::ids::{ChannelId, MemberId};
use zaun_community_protocol::model::TypingMode;

use crate::cache::CommunityData;

/// How long one typing signal shows: the host repeats it at most every 3 s while typing goes on,
/// so two missed repeats end it.
pub const TYPING_SHOWN_MS: u64 = 6_000;

/// Who else is typing in a channel, as the host last said. This client is never among them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TypingNow {
    /// A `named` channel: the members typing.
    Named {
        /// The members.
        member_ids: Vec<MemberId>,
    },
    /// An `anonymous` channel: how many, never who. 3 means "three or more".
    Anonymous {
        /// 1, 2 or 3.
        count: u32,
    },
}

impl TypingNow {
    /// The state a `signal.typing` event describes; `None` when it names nobody.
    #[must_use]
    pub fn from_signal(s: &TypingSignal) -> Option<Self> {
        match (s.count, s.member_ids.is_empty()) {
            (Some(count), _) if count > 0 => Some(Self::Anonymous { count }),
            (_, false) => Some(Self::Named {
                member_ids: s.member_ids.clone(),
            }),
            _ => None,
        }
    }

    /// How many are typing (for an anonymous channel, 3 means "three or more").
    #[must_use]
    pub fn count(&self) -> usize {
        match self {
            Self::Named { member_ids } => member_ids.len(),
            Self::Anonymous { count } => usize::try_from(*count).unwrap_or(usize::MAX),
        }
    }
}

/// A typing state and when it stops showing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TypingSeen {
    /// Who is typing.
    pub now: TypingNow,
    /// When it stops showing, ms since the epoch (this client's clock).
    pub until_ms: u64,
}

impl CommunityData {
    /// Who else is typing in `channel` at `now_ms`, if anyone.
    #[must_use]
    pub fn typing_in(&self, channel: &ChannelId, now_ms: u64) -> Option<&TypingNow> {
        self.typing
            .get(channel)
            .filter(|t| t.until_ms > now_ms)
            .map(|t| &t.now)
    }

    /// The channel's typing setting (`named` when the cache does not have the channel).
    #[must_use]
    pub fn typing_mode(&self, channel: &ChannelId) -> TypingMode {
        self.channels
            .get(channel)
            .map_or(TypingMode::Named, |c| c.typing)
    }

    /// Records a `signal.typing` event received at `now_ms`.
    pub(crate) fn saw_typing(&mut self, s: &TypingSignal, now_ms: u64) {
        match TypingNow::from_signal(s) {
            Some(now) => {
                let until_ms = now_ms.saturating_add(TYPING_SHOWN_MS);
                self.typing
                    .insert(s.channel_id, TypingSeen { now, until_ms });
            }
            None => {
                self.typing.remove(&s.channel_id);
            }
        }
    }
}
