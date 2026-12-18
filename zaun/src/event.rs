//! What a [`Client`](crate::Client) reports. The cache is already updated when an event arrives.

use zaun_community_protocol::command::object::{
    Attachment, Component, Embed, InteractionMetadata, Mentions, MessageKind,
};
use zaun_community_protocol::event::{Event as Catalogue, RemovalReason};
use zaun_community_protocol::ids::{ChannelId, CommunityId, HostId, MemberId, MessageId};

/// A new message in a channel this member can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The community.
    pub community: CommunityId,
    /// The channel.
    pub channel: ChannelId,
    /// The message's position in the channel.
    pub sequence: u64,
    /// The message.
    pub id: MessageId,
    /// Who wrote it.
    pub author: MemberId,
    /// Its text (empty when it has embeds or attachments instead).
    pub content: String,
    /// Its rich embeds; their pictures are among `attachments`.
    pub embeds: Vec<Embed>,
    /// A bot's buttons, selects and layout (§8.14); empty for a person's message.
    pub components: Vec<Component>,
    /// Message flags (`flags::SUPPRESS_EMBEDS`, `IS_COMPONENTS_V2`, `LOADING`, …), 0 for none.
    pub flags: u32,
    /// The interaction a bot's reply answers.
    pub interaction: Option<InteractionMetadata>,
    /// The message it answers, if any.
    pub reply_to: Option<MessageId>,
    /// Who it mentions, as the host honoured them (for a post of this client's: as asked).
    pub mentions: Mentions,
    /// Files on the message; an [`Attachment`](crate::Attachment) handle downloads one.
    pub attachments: Vec<Attachment>,
    /// Stickers (specification §8.16), in order; an id the catalogue no longer has is a
    /// deleted sticker, shown as a placeholder.
    pub stickers: Vec<zaun_community_protocol::ids::ExpressionId>,
    /// A system message's kind (`MessageKind::Pin`: "pinned a message"); `Default` for an
    /// ordinary one.
    pub kind: MessageKind,
    /// The message a system message is about (for a pin notice, the pinned message).
    pub reference: Option<MessageId>,
    /// When the host accepted it, ms since the epoch.
    pub timestamp: u64,
    /// DM: it is in a direct message, not a community channel.
    pub is_dm: bool,
}

/// One thing that happened.
#[derive(Debug, Clone)]
pub enum Event {
    /// A community is connected and its cache is loaded: after a join, a creation, a restart,
    /// or the host coming back.
    Ready(CommunityId),
    /// The community's bots and their commands loaded (after `Ready`); later changes come as
    /// `bot.*` and `command.updated` updates.
    Apps(CommunityId),
    /// presence: the community's presences loaded (after `Ready`).
    Presences(CommunityId),
    /// A new message (`message.created`).
    Message(Message),
    /// Any other community event, after the cache applied it.
    Update {
        /// The community.
        community: CommunityId,
        /// The channel, for a channel event.
        channel: Option<ChannelId>,
        /// The member who caused it, when the host names one.
        actor: Option<MemberId>,
        /// The event.
        event: Box<Catalogue>,
    },
    /// This client was removed from a community (kicked, banned, left, …); it is forgotten.
    Removed {
        /// The community.
        community: CommunityId,
        /// Why.
        reason: RemovalReason,
    },
    /// The community's owner handed it to a new host (a verified descriptor update, or
    /// [`Community::follow`](crate::Community::follow)); this client is moving there and retries
    /// until that host has the community.
    Moving {
        /// The community.
        community: CommunityId,
        /// The new host.
        host: HostId,
    },
    /// This client re-authenticated at the community's new host with the same member id,
    /// resumed from its own cursors and dropped the old host.
    Moved {
        /// The community.
        community: CommunityId,
        /// The new host.
        host: HostId,
    },
    /// The new host refused this member (`BANNED`, `NOT_FOUND` or `FORBIDDEN`); the move is
    /// given up and the community stays saved as it was.
    MoveRefused {
        /// The community.
        community: CommunityId,
        /// The host's error code.
        code: String,
    },
    /// The connection to a community's host closed; the community stays saved.
    Disconnected(CommunityId),
    /// Something is wrong with a community's connection that waiting alone may not mend (the
    /// host's welcome has not come for [`WELCOME_WAIT_MS`](crate::WELCOME_WAIT_MS), the host's
    /// messages fail to decrypt). Repairs follow by themselves; `Client::repair_connection`
    /// asks for one now. [`Event::ConnectionRepaired`] says when it is over.
    ConnectionProblem {
        /// The community.
        community: CommunityId,
        /// What is wrong.
        problem: crate::ConnectionProblem,
    },
    /// A repair of a community's connection started: a new ratchet with the host (SimpleX's
    /// "fix connection"), then a new hello. `manual`: asked by `repair_connection`; `attempt`
    /// counts the repairs since the connection last worked.
    ConnectionRepairing {
        /// The community.
        community: CommunityId,
        /// Asked for by the application.
        manual: bool,
        /// The repair's number since the connection last worked, from 1.
        attempt: u32,
    },
    /// A repair did not mend the connection in time, or could not start; another follows later
    /// (or press `repair_connection` again). `detail` is for people and logs.
    ConnectionBroken {
        /// The community.
        community: CommunityId,
        /// Why, in words.
        detail: String,
    },
    /// The connection works again (its welcome verified) after a problem was reported.
    ConnectionRepaired(CommunityId),
    /// The host that answered at the community's saved (or new) address is not delegated
    /// that address (specification §4.2 field 5): it may be relaying or impersonating the
    /// community's host. Nothing secret was sent and it is not tried again; tell the user.
    HostNotDelegated(CommunityId),
    /// No SimpleX relay is reachable (`true`), or one is again (`false`).
    Offline(bool),
    /// Something was ignored safely; the text names no content or secret.
    Warning(String),
    /// DM: a direct message became known (opened by either side, or found in a snapshot).
    DmCreated {
        /// The community.
        community: CommunityId,
        /// The DM.
        dm: crate::dm::DmChannel,
    },
    /// DM: this member closed a direct message.
    DmClosed {
        /// The community.
        community: CommunityId,
        /// The DM's channel.
        channel: ChannelId,
    },
    /// A direct-message request made to this member, or by it (ADR-0025).
    DmRequestAdded {
        /// The community.
        community: CommunityId,
        /// The request.
        request: Box<zaun_community_protocol::command::dm_request::DmRequest>,
    },
    /// A request is gone: cancelled, declined here, expired, or one of the two left.
    DmRequestClosed {
        /// The community.
        community: CommunityId,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// Why.
        reason: zaun_community_protocol::event::DmRequestEnd,
    },
    /// A request was accepted: by this member (from another session too), or by `member`
    /// for one this member made, whose link this client is joining now; the contact follows.
    DmRequestAccepted {
        /// The community.
        community: CommunityId,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// The other person.
        member: MemberId,
    },
    /// A request this member made was accepted, but its answer did not check out (another
    /// key than the one first seen, a bad signature) or could not be joined; nothing was
    /// joined.
    DmRequestFailed {
        /// The community.
        community: CommunityId,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// Why, in words.
        detail: String,
    },
    /// A contact (a SimpleX friend Zaun made: [`crate::contacts`]) is new, connected or
    /// changed.
    ContactChanged(Box<simplex_client::types::model::Friend>),
    /// A contact was removed, by either side.
    ContactRemoved(i64),
    /// A message in a contact's chat, new or changed.
    ContactMessage {
        /// The message.
        message: Box<simplex_client::ChatMessage>,
        /// Whether it changed (an edit, a reaction, a file's progress) rather than arrived.
        update: bool,
    },
    /// Someone asked to connect through the user's SimpleX address.
    ContactRequest(simplex_client::types::model::FriendRequest),
    /// The channel's events were older than the host keeps (`RESYNC_REQUIRED`): the stream
    /// restarted at its head, and what came in between is only in `message.history`.
    ChannelResync {
        /// The community.
        community: CommunityId,
        /// The channel.
        channel: ChannelId,
    },
    /// Part of an attachment this client is downloading arrived: `received` of `total`
    /// bytes. The file is checked once whole; this says only how far it got.
    DownloadProgress {
        /// The community.
        community: CommunityId,
        /// The attachment.
        attachment: zaun_community_protocol::ids::AttachmentId,
        /// Bytes received so far.
        received: u64,
        /// The attachment's size.
        total: u64,
    },
    /// A post made with `Channel::send_pending` that the host accepted.
    Sent {
        /// The pending post's number.
        pending: u64,
        /// The message as posted.
        message: Message,
    },
    /// A post made with `Channel::send_pending` that did not go through.
    SendFailed {
        /// The pending post's number.
        pending: u64,
        /// The community.
        community: CommunityId,
        /// The channel.
        channel: ChannelId,
        /// Why.
        error: String,
    },
    /// A user action was refused for now by a rate limit or slowmode, or this client holds it
    /// back so the host does not: it waits in the client and goes once the hold passes.
    RateLimited(crate::rate::RateHold),
    /// A hold told as [`Event::RateLimited`] passed: what it held goes now.
    RateLimitCleared(crate::rate::RateHold),
}
