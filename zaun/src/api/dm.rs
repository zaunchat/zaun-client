//! Direct messages with bots: open, list, close, and the member's DM setting.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};

use crate::client::Client;
use crate::dm::{
    DmChannel, DmChannels, DmClose, DmList, DmOpen, DmSettings, SettingsGet, SettingsUpdate,
};
use crate::driver::Request;
use crate::error::Result;

impl Client {
    /// Sends a DM command, then applies its answer to the cache and says what changed.
    fn dm_command<B>(&self, community: CommunityId, body: B) -> Result<B::Response>
    where
        B: Body + Serialize + Send + 'static,
        B::Response: DeserializeOwned + Serialize,
    {
        let request = serde_json::to_value(&body).unwrap_or(Value::Null);
        let answer = self.command(community, None, body)?;
        let value = serde_json::to_value(&answer).unwrap_or(Value::Null);
        for event in crate::dm::settle(self.shared_cache(), community, B::NAME, &request, &value) {
            let _ = self.tell(Request::Emit(event));
        }
        Ok(answer)
    }

    /// Opens (or finds) the DM with `member`; idempotent.
    ///
    /// # Errors
    /// `FORBIDDEN{reason:"dms_closed"}` (the member turned DMs from bots off),
    /// `RATE_LIMITED{category:"dms"}`, `NOT_FOUND`, or no answer.
    pub(crate) fn open_dm(&self, community: CommunityId, member: MemberId) -> Result<DmChannel> {
        self.dm_command(community, DmOpen { member_id: member })
    }

    /// Closes a DM for this member; it leaves the cache.
    ///
    /// # Errors
    /// `NOT_FOUND` or no answer.
    pub(crate) fn close_dm(&self, community: CommunityId, channel: ChannelId) -> Result<()> {
        self.dm_command(
            community,
            DmClose {
                channel_id: channel,
            },
        )
        .map(drop)
    }

    /// Reloads this member's open DMs from the host into the cache.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn fetch_dms(&self, community: CommunityId) -> Result<Vec<DmChannel>> {
        let list: DmChannels = self.dm_command(community, DmList {})?;
        Ok(list.channels)
    }

    /// This member's DM setting.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn dm_settings(&self, community: CommunityId) -> Result<DmSettings> {
        self.command(community, None, SettingsGet {})
    }

    /// Lets bots open DMs with this member, or not.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn set_dms_from_bots(
        &self,
        community: CommunityId,
        allow: bool,
    ) -> Result<DmSettings> {
        self.command(
            community,
            None,
            SettingsUpdate {
                dms_from_bots: Some(allow),
            },
        )
    }
}
