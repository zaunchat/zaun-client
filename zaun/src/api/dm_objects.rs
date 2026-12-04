//! The DM calls on the object handles, as discord.js has them (`member.send`, `channel.isDMBased`).

use zaun_community_protocol::ids::ChannelId;

use crate::compose::MessageOptions;
use crate::dm::DmSettings;
use crate::error::Result;
use crate::objects::{Channel, Community, Member, Message};

impl Community {
    /// This member's open DMs, from the cache.
    #[must_use]
    pub fn dms(&self) -> Vec<Channel> {
        let ids: Vec<ChannelId> = self
            .client
            .read(&self.id, |c| c.dms.keys().copied().collect())
            .unwrap_or_default();
        ids.into_iter().map(|id| self.channel(id)).collect()
    }

    /// Reloads the open DMs from the host.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn fetch_dms(&self) -> Result<Vec<Channel>> {
        let dms = self.client.fetch_dms(self.id)?;
        Ok(dms.iter().map(|d| self.channel(d.channel_id)).collect())
    }

    /// This member's DM setting.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn dm_settings(&self) -> Result<DmSettings> {
        self.client.dm_settings(self.id)
    }

    /// Lets bots open DMs with this member (`true`), or not.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn set_dms_from_bots(&self, allow: bool) -> Result<DmSettings> {
        self.client.set_dms_from_bots(self.id, allow)
    }
}

impl Member {
    /// The DM with this member, opened if needed (a bot DMs a member; a member DMs a bot).
    ///
    /// # Errors
    /// `FORBIDDEN{reason:"dms_closed"}`, `RATE_LIMITED{category:"dms"}`, `NOT_FOUND`, or no
    /// answer.
    pub fn dm(&self) -> Result<Channel> {
        let dm = self.community.client.open_dm(self.community.id, self.id)?;
        Ok(self.community.channel(dm.channel_id))
    }

    /// Sends this member a direct message: opens the DM, then posts in it.
    ///
    /// # Errors
    /// What [`dm`](Self::dm) and [`Channel::send`] refuse.
    pub fn send(&self, options: impl Into<MessageOptions>) -> Result<Message> {
        self.dm()?.send(options)
    }
}

impl Channel {
    /// Whether it is a direct message, not a community channel.
    #[must_use]
    pub fn is_dm(&self) -> bool {
        self.community
            .client
            .read(&self.community.id, |c| c.dms.contains_key(&self.id))
            .unwrap_or(false)
    }

    /// The other participant of a DM; `None` for a community channel.
    #[must_use]
    pub fn recipient(&self) -> Option<Member> {
        let community = &self.community;
        let me = community.me().map(|m| m.id());
        let other = community
            .client
            .read(&community.id, |c| {
                c.dms.get(&self.id).map(|d| d.other(me.unwrap_or(c.me)))
            })
            .flatten()?;
        Some(community.member(other))
    }

    /// Closes a DM for this member.
    ///
    /// # Errors
    /// `NOT_FOUND` or no answer.
    pub fn close_dm(&self) -> Result<()> {
        self.community.client.close_dm(self.community.id, self.id)
    }
}
