//! What a [`Client`] reports, as objects that act for themselves. The cache is already
//! updated when an event arrives.

use zaun_community_protocol::command::object::{Embed, Mentions};
use zaun_community_protocol::event::{Event as Catalogue, RemovalReason, VoiceLeftReason};
use zaun_community_protocol::ids::HostId;

use crate::bots::{EphemeralReply, Interaction, InteractionFailure, ModalOpen, Suggestions};
use crate::client::Client;
use crate::event::Event as Inner;
use crate::objects::{Channel, Community, Member, Message, PartialMessage, Role};

/// One thing that happened.
#[derive(Debug, Clone)]
pub enum Event {
    /// A channel's pins changed.
    PinsUpdate {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::PinsUpdated>,
    },
    /// A member was banned.
    MemberBan {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::MemberBanChanged>,
    },
    /// A member was unbanned.
    MemberUnban {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::MemberBanChanged>,
    },
    /// An invitation was created.
    InviteCreate {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::InviteCreated>,
    },
    /// An invitation was redeemed.
    InviteUse {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::InviteUsed>,
    },
    /// An AutoMod rule changed.
    AutomodRulesUpdate {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::AutomodRulesUpdated>,
    },
    /// An AutoMod rule matched.
    AutomodAlert {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::event::AutomodAlert>,
    },
    /// Command overrides changed.
    CommandPermissionsUpdate {
        /// The community.
        community: Community,
        /// Its channel, when the event belongs to one.
        channel: Option<Channel>,
        /// Who caused it, when the host names one.
        actor: Option<Member>,
        /// The protocol body.
        data: Box<zaun_community_protocol::command::object::CommandPermissions>,
    },
    /// A community is connected and its cache loaded: after a join, a creation, a restart, or
    /// the host coming back.
    Ready(Community),
    /// The community's bots and their commands loaded (just after [`Event::Ready`]).
    AppsReady(Community),
    /// Who is online loaded (just after [`Event::Ready`]); [`Community::presences`] has it.
    PresencesReady(Community),
    /// A member's status or activity changed; offline members leave
    /// [`Community::presences`].
    PresenceUpdate {
        /// The community.
        community: Community,
        /// What everyone sees now.
        presence: crate::Presence,
    },
    /// A bot's commands changed ([`Community::commands`] has the new list).
    CommandsUpdate {
        /// The community.
        community: Community,
        /// The bot.
        bot: zaun_community_protocol::ids::BotId,
    },
    /// A bot was installed, updated, re-granted, enabled, disabled or crashed: its card.
    BotUpdate {
        /// The community.
        community: Community,
        /// The bot's public card.
        card: Box<zaun_community_protocol::command::object::BotCard>,
    },
    /// A bot was removed.
    BotRemove {
        /// The community.
        community: Community,
        /// The bot.
        bot: zaun_community_protocol::ids::BotId,
        /// Its member.
        member: Member,
    },
    /// A custom emoji or sticker was created or changed ([`Community::expressions`] has it;
    /// specification §8.16).
    ExpressionUpdate {
        /// The community.
        community: Community,
        /// The expression as it is now.
        expression: Box<zaun_community_protocol::command::object::Expression>,
        /// It is new.
        created: bool,
    },
    /// A custom emoji or sticker was deleted: messages keep its id (`:name:` for an emoji, a
    /// placeholder for a sticker).
    ExpressionDelete {
        /// The community.
        community: Community,
        /// The expression.
        expression: zaun_community_protocol::ids::ExpressionId,
        /// What it was.
        kind: zaun_community_protocol::command::object::ExpressionKind,
    },
    /// As a bot: someone used one of this bot's commands, components or modals.
    InteractionCreate(Box<Interaction>),
    /// A bot's ephemeral reply to this member.
    InteractionReply(EphemeralReply),
    /// A bot asks this member to fill in a modal.
    ModalOpen(ModalOpen),
    /// A bot's autocomplete suggestions.
    Autocomplete(Suggestions),
    /// One of this member's interactions got no answer.
    InteractionFail(InteractionFailure),
    /// A new message.
    MessageCreate(Message),
    /// A message was edited by its author.
    MessageUpdate {
        /// The message.
        message: PartialMessage,
        /// Its author, when the host said (only an author edits).
        author: Option<Member>,
        /// Its new text.
        content: String,
        /// Its new embeds; `None` when the edit left them as they were, `Some` of none when
        /// it removed them all.
        embeds: Option<Vec<Embed>>,
        /// Who it mentions now, as the host honoured them; `None` when the edit left its
        /// mentions as they were (a 0.3 host never says).
        mentions: Option<Mentions>,
        /// When it was edited, ms since the Unix epoch.
        edited_at: u64,
    },
    /// A message was deleted.
    MessageDelete {
        /// The message.
        message: PartialMessage,
        /// Who deleted it, when the host said.
        by: Option<Member>,
    },
    /// Several messages were deleted at once.
    MessageDeleteBulk {
        /// The channel.
        channel: Channel,
        /// The messages.
        messages: Vec<PartialMessage>,
    },
    /// Someone added a reaction.
    ReactionAdd(Reaction),
    /// Someone took a reaction off.
    ReactionRemove(Reaction),
    /// A channel was made, or became visible to this member.
    ChannelCreate(Channel),
    /// A channel changed.
    ChannelUpdate(Channel),
    /// A channel was deleted, or is no longer visible to this member.
    ChannelDelete(Channel),
    /// A role was made.
    RoleCreate(Role),
    /// A role changed.
    RoleUpdate(Role),
    /// A role was deleted.
    RoleDelete(Role),
    /// Someone joined the community.
    MemberAdd(Member),
    /// A member changed: their name, roles or timeout.
    MemberUpdate(Member),
    /// A member left or was removed.
    MemberRemove(Member),
    /// Someone joined, left or changed state in a voice channel.
    VoiceStateUpdate(VoiceState),
    /// The community's profile changed.
    CommunityUpdate(Community),
    /// This client left a community, or was removed from it (kicked, banned, …); it is
    /// forgotten here, keys and saved state included. A removal while this client was away
    /// comes on its next session, from a host after 0.4.0 (which says it again after a
    /// welcome without the binding, or sends an uncorrelated `BANNED`).
    CommunityDelete {
        /// The community.
        community: Community,
        /// Why.
        reason: RemovalReason,
    },
    /// The owner handed the community to a new host; this client is moving there.
    CommunityMoving {
        /// The community.
        community: Community,
        /// The new host.
        host: HostId,
    },
    /// This client moved with its community to the new host.
    CommunityMoved {
        /// The community.
        community: Community,
        /// The new host.
        host: HostId,
    },
    /// The new host refused this member; the move is given up.
    CommunityMoveRefused {
        /// The community.
        community: Community,
        /// The host's error code.
        code: String,
    },
    /// The connection to a community's host closed; the community stays saved.
    Disconnect(Community),
    /// The host that answered for a community is not delegated the address dialled: it may
    /// be relaying or impersonating the community's host. Nothing secret was sent, and it is
    /// not tried again until a restart; tell the user.
    HostNotDelegated(Community),
    /// Something is wrong with a community's connection that waiting alone may not mend;
    /// repairs follow by themselves ([`Community::repair_connection`] asks for one now).
    ConnectionProblem {
        /// The community.
        community: Community,
        /// What is wrong.
        problem: crate::ConnectionProblem,
    },
    /// A repair of a community's connection started (a new ratchet with the host, then a new
    /// hello); `attempt` counts them since it last worked.
    ConnectionRepairing {
        /// The community.
        community: Community,
        /// Asked for by the application.
        manual: bool,
        /// The repair's number since the connection last worked, from 1.
        attempt: u32,
    },
    /// A repair did not mend the connection in time, or could not start; another follows.
    ConnectionBroken {
        /// The community.
        community: Community,
        /// Why, in words.
        detail: String,
    },
    /// The connection works again after a problem was reported.
    ConnectionRepaired(Community),
    /// No SimpleX relay is reachable.
    Offline,
    /// A relay is reachable again.
    Online,
    /// Something was ignored safely; the text names no content or secret.
    Warning(String),
    /// DM: a direct message became known: opened by either side, or found when the
    /// community loaded. `recipient` is the other participant.
    DmCreate {
        /// The DM's channel; post with [`Channel::send`](crate::Channel::send).
        channel: Channel,
        /// The other participant.
        recipient: Member,
    },
    /// DM: this member closed a direct message.
    DmDelete(Channel),
    /// A direct-message request made to this member, or by it (ADR-0025).
    DmRequestAdd {
        /// The community.
        community: Community,
        /// The request.
        request: Box<zaun_community_protocol::command::dm_request::DmRequest>,
    },
    /// A direct-message request is gone.
    DmRequestClose {
        /// The community.
        community: Community,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// Why.
        reason: zaun_community_protocol::event::DmRequestEnd,
    },
    /// A direct-message request was accepted; for one this member made, the contact is
    /// joining now and follows as [`Event::ContactChange`].
    DmRequestAccept {
        /// The community.
        community: Community,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// The other person.
        member: Member,
    },
    /// A request this member made was accepted, but the answer did not check out; nothing
    /// was joined.
    DmRequestFail {
        /// The community.
        community: Community,
        /// The request.
        request: zaun_community_protocol::ids::DmRequestId,
        /// Why, in words.
        detail: String,
    },
    /// A contact is new, connected or changed.
    ContactChange(Box<simplex_client::types::model::Friend>),
    /// A contact was removed, by either side.
    ContactRemove(i64),
    /// A message in a contact's chat arrived (`update: false`) or changed.
    ContactMessage {
        /// The message.
        message: Box<simplex_client::ChatMessage>,
        /// Whether it changed rather than arrived.
        update: bool,
    },
    /// Someone asked to connect through the user's SimpleX address.
    ContactRequest(simplex_client::types::model::FriendRequest),
    /// The channel's events were older than the host keeps (`RESYNC_REQUIRED`): new ones
    /// arrive again, but what came in between is only in its history. Page
    /// [`Channel::messages`] again and drop what was shown of it.
    ChannelResync(Channel),
    /// A post made with [`Channel::send_pending`](crate::Channel::send_pending) is in: the
    /// host accepted it as `message`, which replaces the pending one shown (matched by
    /// `pending`). Its `message.created` may also arrive as a [`Event::MessageCreate`].
    MessageSent {
        /// The [`PendingMessage::pending`](crate::PendingMessage::pending) number.
        pending: u64,
        /// The message as the host keeps it.
        message: Message,
    },
    /// A post made with [`Channel::send_pending`](crate::Channel::send_pending) did not go
    /// through; the pending one shown should say so.
    MessageSendFailed {
        /// The [`PendingMessage::pending`](crate::PendingMessage::pending) number.
        pending: u64,
        /// Its channel.
        channel: Channel,
        /// Why (the host refused, an upload failed, or the connection gave up).
        error: String,
    },
    /// A user action was refused for now by a rate limit or slowmode, or this client holds it
    /// back so the host does not refuse it: it waits in the client (an outbox post's state
    /// says so too) and goes, in order, once the hold passes. Show "you can send again in …"
    /// counting down to [`RateHold::until`](crate::RateHold::until).
    RateLimited(crate::RateHold),
    /// A hold told as [`Event::RateLimited`] passed: what it held goes now.
    RateLimitCleared(crate::RateHold),
    /// Part of an attachment this client is downloading arrived (each change of its
    /// percentage): `received` of `total` bytes. The download still checks the whole file.
    DownloadProgress {
        /// The community.
        community: Community,
        /// The attachment.
        attachment: zaun_community_protocol::ids::AttachmentId,
        /// Bytes received so far.
        received: u64,
        /// The attachment's size.
        total: u64,
    },
    /// An attachment changed: kept for good on the host (`attachment.keep`, told to everyone
    /// who reads the channel: `availability` stored, no `expires_at`), keeping it failed
    /// (the keeper only: still `relay`, with `failure`), or a kept upload's verdict (the
    /// uploader only). Messages shown with it take the new record
    /// ([`Message::apply_attachment`]).
    AttachmentUpdate {
        /// The community.
        community: Community,
        /// The channel, when the update came on the channel's stream.
        channel: Option<Channel>,
        /// The attachment as the host has it now.
        attachment: Box<zaun_community_protocol::command::object::Attachment>,
    },
    /// Who else is typing in a channel (typing): the host's whole list, which replaces the one
    /// before (members by id in a `named` channel, only how many in an `anonymous` one). It
    /// shows until the next list, or [`TYPING_SHOWN_MS`](crate::TYPING_SHOWN_MS) without one;
    /// a list older than the one shown is never reported. [`Channel::typing`](crate::Channel::typing)
    /// gives the current state.
    TypingStart {
        /// The channel.
        channel: Channel,
        /// Who, or how many.
        typing: crate::TypingNow,
    },
    /// Nobody else types in the channel any more (typing): the host's list is empty, after a
    /// stop, an expiry or a post.
    TypingStop {
        /// The channel.
        channel: Channel,
    },
    /// Any other community event, as the protocol has it.
    Raw {
        /// The community.
        community: Community,
        /// The channel, for a channel event.
        channel: Option<Channel>,
        /// Who caused it, when the host names them.
        actor: Option<Member>,
        /// The event.
        event: Box<Catalogue>,
    },
}

/// A reaction added or taken off.
#[derive(Debug, Clone)]
pub struct Reaction {
    /// The message.
    pub message: PartialMessage,
    /// The emoji.
    pub emoji: String,
    /// Who reacted.
    pub member: Member,
}

/// Someone's state in a voice channel.
#[derive(Debug, Clone)]
pub struct VoiceState {
    /// Who.
    pub member: Member,
    /// The voice channel.
    pub channel: Channel,
    /// They joined it now.
    pub joined: bool,
    /// They left it now: why, and where to, when a moderator moved them.
    pub left: Option<VoiceLeave>,
    /// Their mute and deafen state; `None` when they left.
    pub mute: Option<VoiceMute>,
}

/// Why someone left a voice channel.
#[derive(Debug, Clone)]
pub struct VoiceLeave {
    /// Why.
    pub reason: VoiceLeftReason,
    /// The channel a moderator moved them to.
    pub moved_to: Option<Channel>,
}

/// Someone's mute and deafen state in a voice channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent flags, as the host sends them"
)]
pub struct VoiceMute {
    /// Muted by themselves.
    pub self_mute: bool,
    /// Deafened by themselves.
    pub self_deaf: bool,
    /// Camera enabled.
    pub self_video: bool,
    /// Screen sharing enabled.
    pub self_stream: bool,
    /// Muted by a moderator.
    pub server_mute: bool,
    /// Deafened by a moderator.
    pub server_deaf: bool,
}

impl Client {
    /// The driver's event as the application sees it.
    pub(crate) fn wrap(&self, e: Inner) -> Event {
        let community = |id| self.community(id);
        match e {
            Inner::Ready(c) => Event::Ready(community(c)),
            Inner::Apps(c) => Event::AppsReady(community(c)),
            Inner::Presences(c) => Event::PresencesReady(community(c)),
            Inner::Message(m) => {
                let channel = community(m.community).channel(m.channel);
                Event::MessageCreate(Message {
                    channel,
                    id: m.id,
                    sequence: m.sequence,
                    author: m.author,
                    content: m.content,
                    embeds: m.embeds,
                    components: m.components,
                    flags: m.flags,
                    interaction: m.interaction,
                    reply_to: m.reply_to,
                    mentions: m.mentions,
                    attachments: m.attachments,
                    stickers: m.stickers,
                    kind: m.kind,
                    reference: m.reference,
                    pinned: false,
                    timestamp: m.timestamp,
                })
            }
            Inner::Update {
                community: c,
                channel,
                actor,
                event,
            } => {
                let c = community(c);
                let channel = channel.map(|ch| c.channel(ch));
                let actor = actor.map(|a| c.member(a));
                self.update(c, channel, actor, *event)
            }
            Inner::Removed {
                community: c,
                reason,
            } => Event::CommunityDelete {
                community: community(c),
                reason,
            },
            Inner::Moving { community: c, host } => Event::CommunityMoving {
                community: community(c),
                host,
            },
            Inner::Moved { community: c, host } => Event::CommunityMoved {
                community: community(c),
                host,
            },
            Inner::MoveRefused { community: c, code } => Event::CommunityMoveRefused {
                community: community(c),
                code,
            },
            Inner::Disconnected(c) => Event::Disconnect(community(c)),
            Inner::HostNotDelegated(c) => Event::HostNotDelegated(community(c)),
            Inner::ConnectionProblem {
                community: c,
                problem,
            } => Event::ConnectionProblem {
                community: community(c),
                problem,
            },
            Inner::ConnectionRepairing {
                community: c,
                manual,
                attempt,
            } => Event::ConnectionRepairing {
                community: community(c),
                manual,
                attempt,
            },
            Inner::ConnectionBroken {
                community: c,
                detail,
            } => Event::ConnectionBroken {
                community: community(c),
                detail,
            },
            Inner::ConnectionRepaired(c) => Event::ConnectionRepaired(community(c)),
            Inner::Offline(true) => Event::Offline,
            Inner::Offline(false) => Event::Online,
            Inner::Warning(w) => Event::Warning(w),
            Inner::DmCreated { community: c, dm } => {
                let community = community(c);
                let me = community.me().map_or(dm.participants[0], |m| m.id());
                Event::DmCreate {
                    channel: community.channel(dm.channel_id),
                    recipient: community.member(dm.other(me)),
                }
            }
            Inner::DmClosed {
                community: c,
                channel,
            } => Event::DmDelete(community(c).channel(channel)),
            Inner::DmRequestAdded {
                community: c,
                request,
            } => Event::DmRequestAdd {
                community: community(c),
                request,
            },
            Inner::DmRequestClosed {
                community: c,
                request,
                reason,
            } => Event::DmRequestClose {
                community: community(c),
                request,
                reason,
            },
            Inner::DmRequestAccepted {
                community: c,
                request,
                member,
            } => {
                let community = community(c);
                Event::DmRequestAccept {
                    member: community.member(member),
                    community,
                    request,
                }
            }
            Inner::DmRequestFailed {
                community: c,
                request,
                detail,
            } => Event::DmRequestFail {
                community: community(c),
                request,
                detail,
            },
            Inner::ContactChanged(f) => Event::ContactChange(f),
            Inner::ContactRemoved(id) => Event::ContactRemove(id),
            Inner::ContactMessage { message, update } => Event::ContactMessage { message, update },
            Inner::ContactRequest(r) => Event::ContactRequest(r),
            Inner::ChannelResync {
                community: c,
                channel,
            } => Event::ChannelResync(community(c).channel(channel)),
            Inner::Sent {
                pending,
                message: m,
            } => {
                let channel = community(m.community).channel(m.channel);
                Event::MessageSent {
                    pending,
                    message: Message {
                        channel,
                        id: m.id,
                        sequence: m.sequence,
                        author: m.author,
                        content: m.content,
                        embeds: m.embeds,
                        components: m.components,
                        flags: m.flags,
                        interaction: m.interaction,
                        reply_to: m.reply_to,
                        mentions: m.mentions,
                        attachments: m.attachments,
                        stickers: m.stickers,
                        kind: m.kind,
                        reference: m.reference,
                        pinned: false,
                        timestamp: m.timestamp,
                    },
                }
            }
            Inner::DownloadProgress {
                community: c,
                attachment,
                received,
                total,
            } => Event::DownloadProgress {
                community: community(c),
                attachment,
                received,
                total,
            },
            Inner::SendFailed {
                pending,
                community: c,
                channel,
                error,
            } => Event::MessageSendFailed {
                pending,
                channel: community(c).channel(channel),
                error,
            },
            Inner::RateLimited(hold) => Event::RateLimited(hold),
            Inner::RateLimitCleared(hold) => Event::RateLimitCleared(hold),
        }
    }

    fn update(
        &self,
        community: Community,
        channel: Option<Channel>,
        actor: Option<Member>,
        event: Catalogue,
    ) -> Event {
        let member = |id| community.member(id);
        match (event, channel) {
            (Catalogue::PinsUpdated(data), channel) => Event::PinsUpdate {
                community,
                channel,
                actor,
                data: Box::new(data),
            },
            (Catalogue::MemberBanned(data), channel) => Event::MemberBan {
                community,
                channel,
                actor,
                data: Box::new(data),
            },
            (Catalogue::MemberUnbanned(data), channel) => Event::MemberUnban {
                community,
                channel,
                actor,
                data: Box::new(data),
            },
            (Catalogue::InviteCreated(data), channel) => Event::InviteCreate {
                community,
                channel,
                actor,
                data: Box::new(data),
            },
            (Catalogue::InviteUsed(data), channel) => Event::InviteUse {
                community,
                channel,
                actor,
                data: Box::new(data),
            },
            (Catalogue::AutomodRulesUpdated(data), channel) => Event::AutomodRulesUpdate {
                community,
                channel,
                actor,
                data,
            },
            (Catalogue::AutomodAlert(data), channel) => Event::AutomodAlert {
                community,
                channel,
                actor,
                data,
            },
            (Catalogue::CommandPermissionsUpdated(data), channel) => {
                Event::CommandPermissionsUpdate {
                    community,
                    channel,
                    actor,
                    data: Box::new(data),
                }
            }
            (Catalogue::MessageUpdated(m), Some(channel)) => Event::MessageUpdate {
                message: channel.message(m.message_id),
                author: actor,
                content: m.content,
                embeds: m.embeds,
                mentions: m.mentions,
                edited_at: m.edited_at,
            },
            (Catalogue::MessageDeleted(m), Some(channel)) => Event::MessageDelete {
                message: channel.message(m.message_id),
                by: actor,
            },
            (Catalogue::MessagesBulkDeleted(m), Some(channel)) => Event::MessageDeleteBulk {
                messages: m
                    .message_ids
                    .iter()
                    .map(|id| channel.message(*id))
                    .collect(),
                channel,
            },
            (Catalogue::ReactionAdded(r), Some(channel)) => Event::ReactionAdd(Reaction {
                member: member(r.member_id),
                message: channel.message(r.message_id),
                emoji: r.emoji,
            }),
            (Catalogue::ReactionRemoved(r), Some(channel)) => Event::ReactionRemove(Reaction {
                member: member(r.member_id),
                message: channel.message(r.message_id),
                emoji: r.emoji,
            }),
            (Catalogue::CommunityUpdated(_), _) => Event::CommunityUpdate(community),
            (Catalogue::ChannelCreated(c), _) => {
                Event::ChannelCreate(community.channel(c.channel.channel_id))
            }
            (Catalogue::ChannelUpdated(c), _) => {
                Event::ChannelUpdate(community.channel(c.channel_id))
            }
            (Catalogue::ChannelDeleted(c), _) => {
                Event::ChannelDelete(community.channel(c.channel_id))
            }
            (Catalogue::RoleCreated(r), _) => Event::RoleCreate(community.role(r.role_id)),
            (Catalogue::RoleUpdated(r), _) => Event::RoleUpdate(community.role(r.role_id)),
            (Catalogue::RoleDeleted(r), _) => Event::RoleDelete(community.role(r.role_id)),
            (Catalogue::MemberJoined(m), _) => Event::MemberAdd(member(m.member_id)),
            (Catalogue::MemberUpdated(m), _) => Event::MemberUpdate(member(m.member_id)),
            (Catalogue::MemberRolesUpdated(m), _) => Event::MemberUpdate(member(m.member_id)),
            (Catalogue::MemberTimedOut(m), _) => Event::MemberUpdate(member(m.member_id)),
            (Catalogue::MemberLeft(m), _) => Event::MemberRemove(member(m.member_id)),
            (Catalogue::CommandUpdated(u), _) => Event::CommandsUpdate {
                community,
                bot: u.bot_id,
            },
            (Catalogue::BotUpdated(card), _) => Event::BotUpdate { community, card },
            (Catalogue::ExpressionCreated(c), _) => Event::ExpressionUpdate {
                community,
                expression: Box::new(c.expression),
                created: true,
            },
            (Catalogue::ExpressionUpdated(c), _) => Event::ExpressionUpdate {
                community,
                expression: Box::new(c.expression),
                created: false,
            },
            (Catalogue::ExpressionDeleted(d), _) => Event::ExpressionDelete {
                community,
                expression: d.expression_id,
                kind: d.kind,
            },
            (Catalogue::BotRemoved(r), _) => Event::BotRemove {
                member: member(r.member_id),
                community,
                bot: r.bot_id,
            },
            (Catalogue::InteractionCreated(data), _) => {
                Event::InteractionCreate(Box::new(Interaction { community, data }))
            }
            (Catalogue::InteractionMessage(m), channel) => {
                Event::InteractionReply(EphemeralReply {
                    channel,
                    interaction: m.interaction_id,
                    op: m.op,
                    message: m.message,
                })
            }
            (Catalogue::InteractionModal(m), channel) => Event::ModalOpen(ModalOpen {
                channel,
                interaction: m.interaction_id,
                custom_id: m.custom_id,
                title: m.title,
                components: m.components,
            }),
            (Catalogue::InteractionAutocomplete(a), channel) => Event::Autocomplete(Suggestions {
                community,
                channel,
                interaction: a.interaction_id,
                choices: a.choices,
            }),
            (Catalogue::InteractionFailed(f), channel) => {
                Event::InteractionFail(InteractionFailure {
                    channel,
                    interaction: f.interaction_id,
                    reason: f.reason,
                })
            }
            (Catalogue::VoiceJoined(v), _) => voice(&community, v.channel_id, &v.participant, true),
            (Catalogue::VoiceUpdated(v), _) => {
                voice(&community, v.channel_id, &v.participant, false)
            }
            (Catalogue::VoiceLeft(v), _) => Event::VoiceStateUpdate(VoiceState {
                member: member(v.member_id),
                channel: community.channel(v.channel_id),
                joined: false,
                left: Some(VoiceLeave {
                    reason: v.reason,
                    moved_to: v.moved_to.map(|c| community.channel(c)),
                }),
                mute: None,
            }),
            (Catalogue::AttachmentUpdated(a), channel) => Event::AttachmentUpdate {
                community,
                channel,
                attachment: Box::new(a),
            },
            // The driver hands one member per update.
            (Catalogue::SignalPresence(p), _) => match p.presences.first() {
                Some(one) => Event::PresenceUpdate {
                    community,
                    presence: crate::Presence::from(one),
                },
                None => Event::Warning("an empty presence signal".to_owned()),
            },
            (Catalogue::SignalTyping(t), _) => match crate::TypingNow::from_signal(&t) {
                Some(typing) => Event::TypingStart {
                    channel: community.channel(t.channel_id),
                    typing,
                },
                None => Event::TypingStop {
                    channel: community.channel(t.channel_id),
                },
            },
            (other, channel) => Event::Raw {
                community,
                channel,
                actor,
                event: Box::new(other),
            },
        }
    }
}

fn voice(
    community: &Community,
    channel: zaun_community_protocol::ids::ChannelId,
    p: &zaun_community_protocol::command::object::VoiceParticipant,
    joined: bool,
) -> Event {
    Event::VoiceStateUpdate(VoiceState {
        member: community.member(p.member_id),
        channel: community.channel(channel),
        joined,
        left: None,
        mute: Some(VoiceMute {
            self_mute: p.self_mute,
            self_deaf: p.self_deaf,
            self_video: p.self_video,
            self_stream: p.self_stream,
            server_mute: p.server_mute,
            server_deaf: p.server_deaf,
        }),
    })
}
