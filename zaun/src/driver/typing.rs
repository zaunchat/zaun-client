//! Typing signals out (`signal.typing`, specification §10.5): never in an `off` channel.

use zaun_community_protocol::command::signal::Typing;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::model::TypingMode;

use super::run::Driver;

impl Driver {
    /// Tells the host this member is typing in `channel`, unless the channel takes no typing.
    /// A signal has no answer; one the host throttles or refuses is simply dropped.
    pub(crate) fn typing(&mut self, community: CommunityId, channel: ChannelId) {
        let off = self.cache.lock().ok().is_none_or(|cache| {
            cache
                .get(&community)
                .is_none_or(|c| c.typing_mode(&channel) == TypingMode::Off)
        });
        if off {
            return;
        }
        let Some(link) = self
            .links
            .values_mut()
            .find(|l| l.community == Some(community))
        else {
            return;
        };
        let body = Typing {
            channel_id: Some(channel),
        };
        let _ = link
            .session
            .send_signal(&body, Some(community), Some(channel));
    }
}
