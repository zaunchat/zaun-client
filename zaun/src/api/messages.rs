//! Messages: delete, react, history (posts and edits are in `compose`).

use serde_json::json;
use zaun_community_protocol::command::message;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MessageId};

use crate::client::Client;
use crate::error::Result;

impl Client {
    /// Deletes a message (one's own, or any with `MANAGE_MESSAGES`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn delete_message(
        &self,
        community: CommunityId,
        channel: ChannelId,
        message: MessageId,
    ) -> Result<message::Sequenced> {
        let body = json!({ "message_id": message.to_b64() });
        self.command_json::<message::Delete>(community, Some(channel), body)
    }

    /// Adds this member's `emoji` reaction to a message.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn react(
        &self,
        community: CommunityId,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<()> {
        let body = json!({ "message_id": message.to_b64(), "emoji": emoji });
        self.command_json::<message::ReactionAdd>(community, Some(channel), body)
            .map(|_| ())
    }

    /// Removes this member's `emoji` reaction from a message.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn unreact(
        &self,
        community: CommunityId,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> Result<()> {
        let body = json!({ "message_id": message.to_b64(), "emoji": emoji });
        self.command_json::<message::ReactionRemove>(community, Some(channel), body)
            .map(|_| ())
    }

    /// Up to `limit` (1–100) messages of `channel` before sequence `before`, or the newest.
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`) or did not answer.
    pub(crate) fn history(
        &self,
        community: CommunityId,
        channel: ChannelId,
        before: Option<u64>,
        limit: u32,
    ) -> Result<message::HistoryPage> {
        let body = json!({ "before": before, "limit": limit });
        self.command_json::<message::History>(community, Some(channel), body)
    }
}
