//! Messages: delete, react, history (posts and edits are in `compose`).

use serde_json::json;
use zaun_community_protocol::command::{message, object};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MessageId};

use crate::around::{Around, HistoryWindow};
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

    /// Up to `limit` (1–100) messages of `channel` before sequence `before` (the newest
    /// below it, or the newest of all), or after sequence `after` (the oldest above it);
    /// ascending either way.
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`) or did not answer.
    pub(crate) fn history(
        &self,
        community: CommunityId,
        channel: ChannelId,
        page: message::History,
    ) -> Result<message::HistoryPage> {
        let mut out = self.command(community, Some(channel), page)?;
        // Encrypted channels: the text this member read, which the host never had.
        self.open_history(community, &mut out);
        Ok(out)
    }

    /// About `limit` messages of `channel` around sequence `target` (see [`Around`]).
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`, a lockdown's line) or did not answer.
    pub(crate) fn history_around(
        &self,
        community: CommunityId,
        channel: ChannelId,
        target: u64,
        limit: u32,
    ) -> Result<HistoryWindow<object::Message>> {
        let mut walk = Around::new(target, limit);
        while let Some(page) = walk.next() {
            walk.take(self.history(community, channel, page)?);
        }
        Ok(walk.finish())
    }
}
