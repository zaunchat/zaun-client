//! The DM commands by name, for `command_named` and `command()` from JS.

use serde::de::DeserializeOwned;
use serde_json::Value;
use zaun_community_protocol::client::Session;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::{DmClose, DmList, DmOpen, SettingsGet, SettingsUpdate};
use crate::driver::SendFn;

type Found = Result<(SendFn, &'static str), String>;

fn send<B: Body + DeserializeOwned + Send + 'static>(
    body: &Value,
    community: CommunityId,
    channel: Option<ChannelId>,
) -> Found {
    let body: B = serde_json::from_value(body.clone()).map_err(|e| format!("{}: {e}", B::NAME))?;
    let send: SendFn =
        Box::new(move |s: &mut Session, now| s.send(&body, Some(community), channel, now));
    Ok((send, B::NAME))
}

/// The send of DM command `name`; `None` when `name` is not one.
pub(crate) fn named(
    name: &str,
    body: &Value,
    community: CommunityId,
    channel: Option<ChannelId>,
) -> Option<Found> {
    Some(match name {
        "dm.open" => send::<DmOpen>(body, community, channel),
        "dm.close" => send::<DmClose>(body, community, channel),
        "dm.list" => send::<DmList>(body, community, channel),
        "member.settings.get" => send::<SettingsGet>(body, community, channel),
        "member.settings.update" => send::<SettingsUpdate>(body, community, channel),
        _ => return None,
    })
}
