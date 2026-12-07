//! Who is typing in a channel (`signal.typing`, specification §10.5): named, or only how many.

use serde::Serialize;
use zaun_community_protocol::event::TypingSignal;
use zaun_community_protocol::ids::{ChannelId, MemberId};
use zaun_community_protocol::model::TypingMode;

use crate::cache::CommunityData;

/// How long one typing list shows without a newer one: the host sends the list again at most
/// every 3 s while someone types, and an empty one when they stop or expire, so this only
/// ends a list whose follow-up was lost.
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

    /// Records a `signal.typing` list received at `now_ms`: it replaces the channel's list,
    /// unless its `typing_seq` is not above the last one applied (a late list), which is
    /// ignored. Returns whether it was applied.
    pub(crate) fn saw_typing(&mut self, s: &TypingSignal, now_ms: u64) -> bool {
        let last = self.typing_seq.get(&s.channel_id).copied().unwrap_or(0);
        if s.typing_seq != 0 && s.typing_seq <= last {
            return false;
        }
        self.typing_seq.insert(s.channel_id, s.typing_seq);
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
        true
    }

    /// A new session: what the host said of typing before means nothing now, and its next
    /// `typing_seq` may be lower (another host, a clock stepped back).
    pub(crate) fn forget_typing(&mut self) {
        self.typing.clear();
        self.typing_seq.clear();
    }

    /// A message by `author` arrived in `channel`: it stopped typing there. Only a `named`
    /// list knows who types; an anonymous count waits for the host's next list.
    pub(crate) fn posted(&mut self, channel: ChannelId, author: MemberId) {
        let Some(seen) = self.typing.get_mut(&channel) else {
            return;
        };
        if let TypingNow::Named { member_ids } = &mut seen.now {
            member_ids.retain(|m| *m != author);
            if member_ids.is_empty() {
                self.typing.remove(&channel);
            }
        }
    }
}
