//! A DM channel as the client keeps it, built from the protocol's channel object of kind
//! `dm` (specification §8.13); the member's DM setting is the protocol's.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zaun_community_protocol::command::object::Channel;
use zaun_community_protocol::ids::{ChannelId, MemberId};
use zaun_community_protocol::model::ChannelKind;

pub use zaun_community_protocol::command::dm::Settings as DmSettings;

/// A DM channel: an ordinary channel object of kind `dm` with its two participants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmChannel {
    /// The channel.
    pub channel_id: ChannelId,
    /// Its two members, sorted.
    pub participants: [MemberId; 2],
    /// The rest of the channel object, as the host sent it.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl DmChannel {
    /// A DM learnt only from a message in it: the two members, no other field.
    #[must_use]
    pub fn between(channel_id: ChannelId, a: MemberId, b: MemberId) -> Self {
        let participants = if a <= b { [a, b] } else { [b, a] };
        Self {
            channel_id,
            participants,
            rest: Map::new(),
        }
    }

    /// The DM a channel object describes; `None` for any other kind of channel, or a DM
    /// without exactly two participants.
    #[must_use]
    pub fn from_channel(channel: &Channel) -> Option<Self> {
        if channel.kind != ChannelKind::Dm {
            return None;
        }
        let Value::Object(map) = serde_json::to_value(channel).ok()? else {
            return None;
        };
        serde_json::from_value(Value::Object(map)).ok()
    }

    /// The participant who is not `me` (`me` when both are).
    #[must_use]
    pub fn other(&self, me: MemberId) -> MemberId {
        let [a, b] = self.participants;
        if a == me { b } else { a }
    }
}

/// `dm.list`'s answer, read as client DM channels.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct DmChannels {
    pub(crate) channels: Vec<DmChannel>,
}
