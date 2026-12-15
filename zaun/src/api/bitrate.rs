//! A voice channel's Opus bitrate (specification §8.12): a channel manager sets it.

use zaun_community_protocol::command::channel::Update;
use zaun_community_protocol::json::Patch;

use crate::error::Result;
use crate::objects::Channel;

impl Channel {
    /// Sets this voice channel's Opus bitrate in bits per second, 8 000 to 128 000
    /// (`channel.update`, needs `MANAGE_CHANNELS`); `None` goes back to the host's default.
    /// Everyone in the channel encodes at it from then on: the host's `channel.updated` tells
    /// them, and the cache follows.
    ///
    /// # Errors
    /// [`Error::Refused`](crate::Error::Refused): `BAD_REQUEST` out of bounds or not a voice
    /// channel, `FORBIDDEN` without the permission; or no answer.
    pub fn set_bitrate(&self, bps: Option<u32>) -> Result<()> {
        let body = Update {
            bitrate: bps.map_or(Patch::Clear, Patch::Set),
            ..Update::default()
        };
        self.community
            .client
            .command(self.community.id, Some(self.id), body)
            .map(drop)
    }
}
