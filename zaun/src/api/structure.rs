//! Channels, roles and invitations.

use serde_json::json;
use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::command::object::{Channel, Role};
use zaun_community_protocol::command::{channel, invite, role};
use zaun_community_protocol::ids::{ChannelId, CommunityId, RoleId};
use zaun_community_protocol::model::ChannelKind;

use crate::client::Client;
use crate::error::{Error, Result};

impl Client {
    /// Creates a channel or category (`MANAGE_CHANNELS`), under `parent` if given.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn create_channel(
        &self,
        community: CommunityId,
        name: &str,
        kind: ChannelKind,
        parent: Option<ChannelId>,
    ) -> Result<Channel> {
        let mut body: channel::Create =
            serde_json::from_value(json!({ "kind": kind, "name": name }))
                .map_err(|e| Error::Protocol(e.to_string()))?;
        body.parent_id = parent;
        self.command(community, None, body)
    }

    /// Deletes a channel (`MANAGE_CHANNELS`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn delete_channel(&self, community: CommunityId, channel: ChannelId) -> Result<()> {
        let body = json!({ "channel_id": channel.to_b64() });
        self.command_json::<channel::Delete>(community, Some(channel), body)
            .map(|_| ())
    }

    /// Creates a role (`MANAGE_ROLES`, and only below this member's own top role).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn create_role(
        &self,
        community: CommunityId,
        name: &str,
        permissions: Permissions,
    ) -> Result<Role> {
        let mut body: role::Create = serde_json::from_value(json!({ "name": name }))
            .map_err(|e| Error::Protocol(e.to_string()))?;
        body.permissions = Some(permissions);
        self.command(community, None, body)
    }

    /// Deletes a role (`MANAGE_ROLES`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn delete_role(&self, community: CommunityId, role: RoleId) -> Result<()> {
        let body = json!({ "role_id": role.to_b64() });
        self.command_json::<role::Delete>(community, None, body)
            .map(|_| ())
    }

    /// Makes an invitation (`CREATE_INVITES`): `max_uses` 0 is unlimited, `expires_in_s` none
    /// never expires. The returned link holds the invitation secret: share it, do not log it.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn create_invite(
        &self,
        community: CommunityId,
        max_uses: u32,
        expires_in_s: Option<u64>,
    ) -> Result<String> {
        let body = json!({ "max_uses": max_uses, "expires_in_s": expires_in_s });
        self.command_json::<invite::Create>(community, None, body)
            .map(|c| c.link.expose().to_owned())
    }
}
