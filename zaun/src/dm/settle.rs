//! What a DM command's answer changes in the cache, and the events it says: shared by the
//! native calls and `command()` from JS.

use serde_json::Value;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::{DmChannel, DmChannels};
use crate::driver::Shared;
use crate::event::Event;

/// Applies the answer of DM command `kind` (sent with `request`) to `community`'s cache.
pub(crate) fn settle(
    cache: &Shared,
    community: CommunityId,
    kind: &str,
    request: &Value,
    answer: &Value,
) -> Vec<Event> {
    let Ok(mut cache) = cache.lock() else {
        return Vec::new();
    };
    let Some(c) = cache.get_mut(&community) else {
        return Vec::new();
    };
    let created = |dm: DmChannel| Event::DmCreated { community, dm };
    match kind {
        "dm.open" => serde_json::from_value::<DmChannel>(answer.clone())
            .ok()
            .filter(|dm| c.dms.insert(dm.channel_id, dm.clone()).is_none())
            .map(created)
            .into_iter()
            .collect(),
        "dm.list" => {
            let Ok(list) = serde_json::from_value::<DmChannels>(answer.clone()) else {
                return Vec::new();
            };
            let new: Vec<DmChannel> = list
                .channels
                .iter()
                .filter(|d| !c.dms.contains_key(&d.channel_id))
                .cloned()
                .collect();
            c.dms = list
                .channels
                .into_iter()
                .map(|d| (d.channel_id, d))
                .collect();
            new.into_iter().map(created).collect()
        }
        "dm.close" => request
            .get("channel_id")
            .and_then(|v| serde_json::from_value::<ChannelId>(v.clone()).ok())
            .filter(|channel| c.dms.remove(channel).is_some())
            .map(|channel| Event::DmClosed { community, channel })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}
