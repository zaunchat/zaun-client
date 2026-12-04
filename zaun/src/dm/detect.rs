//! A message on a channel this member cannot otherwise see is in a DM: the host delivers a
//! channel's messages only to members who may read it, and a DM is never among the visible
//! channels. Until the protocol crate decodes `dm.created`, this is how a DM someone else
//! opened becomes known.

use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};

use super::DmChannel;
use crate::cache::CommunityData;

/// Notes a message by `author` on `channel`: whether it is in a DM, and the DM when it was
/// not known before.
pub(crate) fn observe(
    c: &mut CommunityData,
    channel: ChannelId,
    author: MemberId,
) -> (bool, Option<DmChannel>) {
    if c.dms.contains_key(&channel) {
        return (true, None);
    }
    if c.channels.contains_key(&channel) || !c.loaded || author == c.me {
        return (false, None);
    }
    let dm = DmChannel::between(channel, c.me, author);
    c.dms.insert(channel, dm.clone());
    (true, Some(dm))
}

/// Whether `channel` of `community` is a known DM.
pub(crate) fn in_dm(
    cache: &crate::driver::Shared,
    community: CommunityId,
    channel: ChannelId,
) -> bool {
    cache
        .lock()
        .map(|c| {
            c.get(&community)
                .is_some_and(|d| d.dms.contains_key(&channel))
        })
        .unwrap_or(false)
}
