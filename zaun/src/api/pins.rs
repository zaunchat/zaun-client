//! Pinned messages and bulk deletion (specification §8.5 "Pins", `message.bulk_delete`).

use zaun_community_protocol::command::message::{BulkDelete, Pin, Pins, Unpin};
use zaun_community_protocol::command::object::MessageKind;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, MessageId};

use crate::client::Client;
use crate::error::Result;
use crate::objects::{Channel, Message, PartialMessage};

/// One pin of a channel ([`Channel::pins`]): when, by whom, and the message.
#[derive(Debug, Clone)]
pub struct PinnedMessage {
    /// When it was pinned, ms since the Unix epoch (distinct within the channel).
    pub pinned_at: u64,
    /// Who pinned it.
    pub pinned_by: MemberId,
    /// The message.
    pub message: Message,
}

/// A page of a channel's pins, newest pin first.
#[derive(Debug, Clone)]
pub struct PinsPage {
    /// The pins.
    pub pins: Vec<PinnedMessage>,
    /// Whether a readable pin follows: ask again `before` the last `pinned_at`.
    pub has_more: bool,
}

impl Client {
    /// Pins (`true`) or unpins a message (`PIN_MESSAGES` in its channel).
    fn set_pinned(
        &self,
        community: CommunityId,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> Result<()> {
        if pinned {
            let body = Pin {
                message_id: message,
            };
            self.command(community, Some(channel), body).map(drop)
        } else {
            let body = Unpin {
                message_id: message,
            };
            self.command(community, Some(channel), body).map(drop)
        }
    }
}

impl Message {
    /// A system message's kind: [`MessageKind::Pin`] for "pinned a message" (show it as
    /// `<author> pinned a message`, linking to [`reference`](Self::reference)); otherwise
    /// [`MessageKind::Default`].
    #[must_use]
    pub const fn kind(&self) -> MessageKind {
        self.kind
    }

    /// The message a system message is about (for a pin notice, the pinned message).
    #[must_use]
    pub const fn reference(&self) -> Option<MessageId> {
        self.reference
    }

    /// Whether it is pinned in its channel, as the host said when it was read (history and
    /// pins say; a new message is not). [`Event::PinsUpdate`](crate::Event::PinsUpdate)
    /// tells later changes.
    #[must_use]
    pub const fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// Pins it in its channel (`PIN_MESSAGES`); the host posts a pin notice for this member.
    /// Pinning a pinned message changes nothing.
    ///
    /// # Errors
    /// The host refused (a system message, the channel's 250 pins) or did not answer.
    pub fn pin(&mut self) -> Result<()> {
        PartialMessage::from(&*self).pin()?;
        self.pinned = true;
        Ok(())
    }

    /// Unpins it (`PIN_MESSAGES`); unpinning a message that is not pinned changes nothing.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn unpin(&mut self) -> Result<()> {
        PartialMessage::from(&*self).unpin()?;
        self.pinned = false;
        Ok(())
    }
}

impl PartialMessage {
    /// As [`Message::pin`].
    ///
    /// # Errors
    /// As [`Message::pin`].
    pub fn pin(&self) -> Result<()> {
        let c = &self.channel.community;
        c.client.set_pinned(c.id, self.channel.id, self.id, true)
    }

    /// As [`Message::unpin`].
    ///
    /// # Errors
    /// As [`Message::unpin`].
    pub fn unpin(&self) -> Result<()> {
        let c = &self.channel.community;
        c.client.set_pinned(c.id, self.channel.id, self.id, false)
    }
}

impl Channel {
    /// The channel's pins, newest first: up to `limit` (1–50) pinned before `before` (a
    /// `pinned_at`, ms), or the newest. Only pins whose message this member may read are
    /// listed.
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`) or did not answer.
    pub fn pins(&self, before: Option<u64>, limit: u32) -> Result<PinsPage> {
        let c = &self.community;
        let body = Pins {
            channel_id: Some(self.id),
            before,
            limit: Some(limit),
        };
        let page = c.client.command(c.id, Some(self.id), body)?;
        Ok(PinsPage {
            pins: page
                .pins
                .into_iter()
                .map(|p| PinnedMessage {
                    pinned_at: p.pinned_at,
                    pinned_by: p.pinned_by,
                    message: self.message_of(p.message),
                })
                .collect(),
            has_more: page.has_more,
        })
    }

    /// Deletes up to 100 messages of this channel at once (`MANAGE_MESSAGES`, above each
    /// other author); an id that names no live message here is skipped. Returns the ids
    /// deleted, in the order given; one `messages.bulk_deleted` tells everyone.
    ///
    /// # Errors
    /// The host refused (hierarchy: then nothing is deleted) or did not answer.
    pub fn bulk_delete(
        &self,
        messages: &[MessageId],
        reason: Option<&str>,
    ) -> Result<Vec<MessageId>> {
        let c = &self.community;
        let body = BulkDelete {
            message_ids: messages.to_vec(),
            reason: reason.map(str::to_owned),
        };
        Ok(c.client.command(c.id, Some(self.id), body)?.message_ids)
    }
}
