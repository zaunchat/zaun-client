//! Messages: send, reply, edit, delete, react, history.

use serde_json::json;
use zaun_community_protocol::command::message;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MessageId};

use crate::client::Client;
use crate::error::Result;

impl Client {
    /// Posts `content` in `channel`.
    ///
    /// # Errors
    /// The host refused (no `SEND_MESSAGES`, slowmode, too long) or did not answer.
    pub(crate) fn send_message(
        &self,
        community: CommunityId,
        channel: ChannelId,
        content: &str,
    ) -> Result<message::Sent> {
        let body = json!({ "content": content });
        self.command_json::<message::Send>(community, Some(channel), body)
    }

    /// Posts `content` in `channel` as an answer to `to`.
    ///
    /// # Errors
    /// As [`send_message`](Self::send_message).
    pub(crate) fn reply(
        &self,
        community: CommunityId,
        channel: ChannelId,
        to: MessageId,
        content: &str,
    ) -> Result<message::Sent> {
        let body = json!({ "content": content, "reply_to": to.to_b64() });
        self.command_json::<message::Send>(community, Some(channel), body)
    }

    /// Replaces the text of one of this member's messages.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn edit_message(
        &self,
        community: CommunityId,
        channel: ChannelId,
        message: MessageId,
        content: &str,
    ) -> Result<message::Sequenced> {
        let body = json!({ "message_id": message.to_b64(), "content": content });
        self.command_json::<message::Edit>(community, Some(channel), body)
    }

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
