//! A voice channel as a handle, for discord.js-style `channel.join()`.

use zaun_community_protocol::command::object::VoiceParticipant;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::model::ChannelKind;

use super::{VoiceOptions, VoiceSession};
use crate::client::Client;
use crate::error::{Error, Result};

/// A voice channel of a community this client belongs to, from
/// [`Client::voice_channel`].
///
/// ```no_run
/// # fn demo(zaun: &zaun_client::Client, c: zaun_client::protocol::ids::CommunityId,
/// #         lounge: zaun_client::protocol::ids::ChannelId) -> zaun_client::Result<()> {
/// let voice = zaun.voice_channel(c, lounge)?.join()?; // relayed through the host's TURN server
/// # drop(voice); Ok(()) }
/// ```
#[derive(Clone)]
pub struct VoiceChannel {
    client: Client,
    community: CommunityId,
    channel: ChannelId,
}

impl std::fmt::Debug for VoiceChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceChannel")
            .field("community", &self.community)
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

impl VoiceChannel {
    /// The community.
    #[must_use]
    pub const fn community(&self) -> CommunityId {
        self.community
    }

    /// The channel.
    #[must_use]
    pub const fn id(&self) -> ChannelId {
        self.channel
    }

    /// The channel's name, from the cache.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        let c = self.client.community(&self.community)?;
        c.channels.get(&self.channel).map(|ch| ch.name.clone())
    }

    /// Who is in the channel now, from the cache (no key material).
    #[must_use]
    pub fn participants(&self) -> Vec<VoiceParticipant> {
        self.client
            .community(&self.community)
            .and_then(|c| c.channels.get(&self.channel).cloned())
            .and_then(|ch| ch.voice_participants)
            .unwrap_or_default()
    }

    /// Joins with the default options: muted off, media relayed only (no peer learns this
    /// device's address). See [`Client::join_voice`].
    ///
    /// # Errors
    /// As [`Client::join_voice`].
    pub fn join(&self) -> Result<VoiceSession> {
        self.join_with(VoiceOptions::default())
    }

    /// Joins with `options` (a direct path, joining muted or deafened).
    ///
    /// # Errors
    /// As [`Client::join_voice`].
    pub fn join_with(&self, options: VoiceOptions) -> Result<VoiceSession> {
        self.client
            .join_voice(self.community, self.channel, options)
    }
}

impl Client {
    /// The voice channel `channel` of `community`, as a handle to [`join`](VoiceChannel::join).
    ///
    /// # Errors
    /// [`Error::UnknownCommunity`]; [`Error::Voice`] when the cache has no such channel or it
    /// is not a voice channel.
    pub fn voice_channel(
        &self,
        community: CommunityId,
        channel: ChannelId,
    ) -> Result<VoiceChannel> {
        let c = self.community(&community).ok_or(Error::UnknownCommunity)?;
        match c.channels.get(&channel).map(|ch| ch.kind) {
            Some(ChannelKind::Voice) => Ok(VoiceChannel {
                client: self.clone(),
                community,
                channel,
            }),
            Some(_) => Err(Error::Voice("not a voice channel".into())),
            None => Err(Error::Voice("no such channel".into())),
        }
    }

    /// The community's voice channels, in the cache's order.
    #[must_use]
    pub fn voice_channels(&self, community: CommunityId) -> Vec<VoiceChannel> {
        self.community(&community)
            .map(|c| {
                c.channels
                    .values()
                    .filter(|ch| ch.kind == ChannelKind::Voice)
                    .map(|ch| VoiceChannel {
                        client: self.clone(),
                        community,
                        channel: ch.channel_id,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}
