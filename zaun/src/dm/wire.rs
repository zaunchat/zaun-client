//! The DM commands and objects on the wire; defined here until the protocol crate has them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zaun_community_protocol::command::object::Empty;
use zaun_community_protocol::command::{Body, BodyError, Validate};
use zaun_community_protocol::ids::{ChannelId, MemberId};

/// A DM channel: an ordinary channel object of kind `dm` with its two participants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmChannel {
    /// The channel.
    pub channel_id: ChannelId,
    /// Its two members, sorted.
    pub participants: [MemberId; 2],
    /// The rest of the channel object, kept as the host sent it.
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

    /// The participant who is not `me` (`me` when both are).
    #[must_use]
    pub fn other(&self, me: MemberId) -> MemberId {
        let [a, b] = self.participants;
        if a == me { b } else { a }
    }

    /// Whether a channel object is a DM (`kind: {"t": "dm"}`).
    #[must_use]
    pub fn is_dm_object(channel: &Value) -> bool {
        channel.pointer("/kind/t").and_then(Value::as_str) == Some("dm")
    }
}

/// `{dms_from_bots}` of `member.settings.get` / `.update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmSettings {
    /// Bots may open DMs with this member.
    pub dms_from_bots: bool,
}

/// `dm.list` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DmChannels {
    pub(crate) channels: Vec<DmChannel>,
}

/// `dm.open {member_id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DmOpen {
    pub(crate) member_id: MemberId,
}

/// `dm.close {channel_id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DmClose {
    pub(crate) channel_id: ChannelId,
}

/// `dm.list {}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct DmList {}

/// `member.settings.get {}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct SettingsGet {}

/// `member.settings.update {dms_from_bots?}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct SettingsUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dms_from_bots: Option<bool>,
}

macro_rules! body {
    ($($t:ty => $name:literal, $resp:ty;)*) => {$(
        impl Validate for $t {
            fn validate(&self) -> Result<(), BodyError> {
                Ok(())
            }
        }
        impl Body for $t {
            const NAME: &'static str = $name;
            type Response = $resp;
        }
    )*};
}

body! {
    DmOpen => "dm.open", DmChannel;
    DmClose => "dm.close", Empty;
    DmList => "dm.list", DmChannels;
    SettingsGet => "member.settings.get", DmSettings;
    SettingsUpdate => "member.settings.update", DmSettings;
}
