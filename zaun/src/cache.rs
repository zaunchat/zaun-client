//! The local view of one community: filled from `sync.snapshot`, kept current by its events.

use std::collections::BTreeMap;

use zaun_community_protocol::command::object::{
    ApplicationCommand, BotCard, Channel, CommunityProfile, Expression, Member, Role,
    VoiceParticipant,
};
use zaun_community_protocol::command::session::HostAttachments;
use zaun_community_protocol::command::sync::SnapshotItem;
use zaun_community_protocol::event::Event;
use zaun_community_protocol::ids::{BotId, ChannelId, CommandId, CommunityId, MemberId, RoleId};

/// A community as this client last heard of it. Cheap to clone; a clone does not update.
///
/// Every map is bounded by the community itself: entries leave when the host reports the
/// channel, role or member gone. `members` holds the members this client has heard of
/// (events, [`Community::fetch_members`](crate::Community::fetch_members)), not always all.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CommunityData {
    /// The community.
    pub id: CommunityId,
    /// This client's member id in it.
    pub me: MemberId,
    /// Whether this client is the owner.
    pub is_owner: bool,
    /// The host's snapshot has loaded at least once ([`Event::Ready`](crate::Event::Ready)
    /// was said).
    pub loaded: bool,
    /// The community's name, from its descriptor as the host's welcome proved it (empty
    /// until then).
    pub name: String,
    /// Its description, from the same descriptor.
    pub description: Option<String>,
    /// The host-managed profile, once the snapshot has it.
    pub profile: Option<CommunityProfile>,
    /// Channels and categories this member can see.
    pub channels: BTreeMap<ChannelId, Channel>,
    /// DM: this member's open direct messages with bots, by channel. Entries leave when the
    /// DM is closed here or the community is.
    pub dms: BTreeMap<ChannelId, crate::dm::DmChannel>,
    /// Roles, `@everyone` (`RoleId::EVERYONE`) included.
    pub roles: BTreeMap<RoleId, Role>,
    /// Members heard of, this client included once the snapshot arrived.
    pub members: BTreeMap<MemberId, Member>,
    /// What the host takes as attachments (its largest file, the file servers it downloads
    /// from), from its last welcome; `None` before one, or when the host did not say.
    pub attachments: Option<HostAttachments>,
    /// The capabilities this client and the host both support (`frag`, `embeds`, …), from the
    /// host's last welcome; empty before one. Replaced at each welcome, so it never grows.
    pub capabilities: Vec<String>,
    /// The bots' application commands (§8.14), each with its `bot_id`. A bot's whole list is
    /// replaced by `command.updated` and dropped with the bot, so it never outgrows the bots.
    pub commands: BTreeMap<CommandId, ApplicationCommand>,
    /// Installed bots' public cards (§8.13); an entry leaves with `bot.removed`.
    pub bots: BTreeMap<BotId, BotCard>,
    /// Typing: who else is typing per channel ([`CommunityData::typing_in`]). One entry per
    /// channel, replaced by each `signal.typing`, gone with the channel.
    pub typing: BTreeMap<ChannelId, crate::typing::TypingSeen>,
    /// Typing: the `typing_seq` of the last list applied per channel; an older one is stale.
    /// Eviction: gone with the channel.
    pub typing_seq: BTreeMap<ChannelId, u64>,
    /// Presence: every member not offline, as others see them (`presence.list`, then each
    /// `signal.presence`); see [`CommunityData::presence_of`].
    pub presences: BTreeMap<MemberId, zaun_community_protocol::event::PresenceSignal>,
    /// Admitted members, from the host's last `presence.list` (zaun-host 0.11.0 and later);
    /// `None` before one, or from an older host. A client loads every member when there are
    /// few, and only those it shows when there are many.
    pub member_count: Option<u32>,
    /// Members not offline, from the same answer; `presences` holds them once every page
    /// came.
    pub online_count: Option<u32>,
    /// Unread: events of a channel the host reported above this client's cursor
    /// (`channel.activity` digests and early mentions, specification §10.5), per channel. A
    /// channel with none has no entry, and an entry leaves with its channel.
    pub unread: BTreeMap<ChannelId, u64>,
    /// Unread posts: new messages by other members above this client's cursor, as the host
    /// counted them in its digests (`activity.counts`, zaun-host after 0.11.0), per channel;
    /// mentions of this member among them in [`CommunityData::unread_mentions`]. A channel
    /// with none has no entry; an entry leaves with its channel, or once it is read.
    pub unread_posts: BTreeMap<ChannelId, u64>,
    /// Of [`CommunityData::unread_posts`], those that mention this member.
    pub unread_mentions: BTreeMap<ChannelId, u64>,
    /// The host's `mesh_max` (most participants in any voice channel), from its last welcome
    /// (`session.welcome.voice`); `None` before one, or when the host runs no voice. See
    /// [`CommunityData::voice_capacity`].
    pub voice_mesh_max: Option<u32>,
    /// The host's `ice_policy` (who sees a participant's IP address), from the same welcome:
    /// ask the user with [`consent_text`](crate::consent_text) before the first join.
    pub voice_policy: Option<zaun_community_protocol::command::object::IcePolicy>,
    /// The host's limits on custom emoji and stickers (counts and image bytes per community),
    /// from its last welcome (`session.welcome.expressions`); `None` before one, or when the
    /// host named none. See [`CommunityData::expression_quota`].
    pub expression_limits: Option<zaun_community_protocol::command::session::HostExpressions>,
    /// The community's custom emoji and stickers (specification §8.16), by id: the
    /// `expressions` snapshot part, then each `expression.*` event. Bounded by the host's
    /// counts; an entry leaves with `expression.deleted`.
    pub expressions: BTreeMap<zaun_community_protocol::ids::ExpressionId, Expression>,
    /// The catalogue revision `expressions` is at; `None` before the first page.
    pub expressions_rev: Option<String>,
    /// A catalogue arriving over several snapshot pages, swapped in at the last one.
    #[serde(skip)]
    pub(crate) expressions_next:
        Option<BTreeMap<zaun_community_protocol::ids::ExpressionId, Expression>>,
}

impl CommunityData {
    /// The byte size of image `sha3` (an expression's, a member's avatar or banner, or the
    /// community's icon or banner, §8.3, §8.1), so a fetch knows whether it comes inline or as
    /// a file.
    pub(crate) fn image_size(&self, sha3: &[u8; 32]) -> Option<u64> {
        let expression = self.expressions.values().find(|e| e.sha3_256 == sha3);
        expression.map(|e| e.size).or_else(|| {
            let pictures = self.members.values().flat_map(|m| [&m.avatar, &m.banner]);
            let community = self.profile.iter().flat_map(|p| [&p.icon, &p.banner]);
            pictures
                .chain(community)
                .flatten()
                .find(|a| a.hash == sha3)
                .map(|a| a.size)
        })
    }

    pub(crate) fn new(id: CommunityId, me: MemberId, is_owner: bool) -> Self {
        Self {
            id,
            me,
            is_owner,
            loaded: false,
            name: String::new(),
            description: None,
            profile: None,
            channels: BTreeMap::new(),
            dms: BTreeMap::new(),
            roles: BTreeMap::new(),
            members: BTreeMap::new(),
            attachments: None,
            capabilities: Vec::new(),
            commands: BTreeMap::new(),
            bots: BTreeMap::new(),
            typing: BTreeMap::new(),
            typing_seq: BTreeMap::new(),
            presences: BTreeMap::new(),
            member_count: None,
            online_count: None,
            unread: BTreeMap::new(),
            unread_posts: BTreeMap::new(),
            unread_mentions: BTreeMap::new(),
            voice_mesh_max: None,
            voice_policy: None,
            expression_limits: None,
            expressions: BTreeMap::new(),
            expressions_rev: None,
            expressions_next: None,
        }
    }

    /// Unread events of `channel` the host reported (0 when none, or not known).
    #[must_use]
    pub fn unread_in(&self, channel: &ChannelId) -> u64 {
        self.unread.get(channel).copied().unwrap_or(0)
    }

    /// Unread posts of `channel` the host counted (0 when none, not known, or from a host
    /// that does not count).
    #[must_use]
    pub fn unread_posts_in(&self, channel: &ChannelId) -> u64 {
        self.unread_posts.get(channel).copied().unwrap_or(0)
    }

    /// Unread posts of `channel` that mention this member, as the host counted them.
    #[must_use]
    pub fn unread_mentions_in(&self, channel: &ChannelId) -> u64 {
        self.unread_mentions.get(channel).copied().unwrap_or(0)
    }

    /// Takes the voice settings of the host's latest welcome (`None`: voice is off there).
    pub(crate) fn set_host_voice(
        &mut self,
        voice: Option<&zaun_community_protocol::command::session::HostVoice>,
    ) {
        self.voice_mesh_max = voice.map(|v| v.mesh_max);
        self.voice_policy = voice.map(|v| v.ice_policy);
    }

    /// How many may be in voice channel `channel` at once (specification §8.12): its
    /// `user_limit` capped by the host's `mesh_max` (from the welcome), or `mesh_max` without
    /// one. `None` for a channel not known or not voice, and while the host's welcome named no
    /// voice (not yet heard, or voice is off there).
    #[must_use]
    pub fn voice_capacity(&self, channel: &ChannelId) -> Option<u32> {
        let c = self.channels.get(channel)?;
        if !matches!(
            c.kind,
            zaun_community_protocol::model::ChannelKind::Voice
                | zaun_community_protocol::model::ChannelKind::Stage
        ) {
            return None;
        }
        let mesh = self.voice_mesh_max?;
        Some(c.user_limit.map_or(mesh, |n| n.min(mesh)))
    }

    /// Replaces bot `bot`'s commands (`command.updated`, or its part of `command.list`).
    pub(crate) fn set_commands(&mut self, bot: BotId, commands: &[ApplicationCommand]) {
        self.commands.retain(|_, c| c.bot_id != Some(bot));
        for c in commands {
            if let Some(id) = c.command_id {
                let mut c = c.clone();
                c.bot_id = Some(bot);
                self.commands.insert(id, c);
            }
        }
    }

    /// Whether the host's last welcome listed `capability`.
    #[must_use]
    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    /// The first channel named `name` (channel names are not unique).
    #[must_use]
    pub fn channel_by_name(&self, name: &str) -> Option<&Channel> {
        self.channels.values().find(|c| c.name == name)
    }

    /// The first role named `name`.
    #[must_use]
    pub fn role_by_name(&self, name: &str) -> Option<&Role> {
        self.roles.values().find(|r| r.name == name)
    }

    /// Channels in display order: by position, categories' children after them.
    #[must_use]
    pub fn ordered_channels(&self) -> Vec<&Channel> {
        let mut list: Vec<&Channel> = self.channels.values().collect();
        list.sort_by_key(|c| {
            (
                c.parent_id.map(|p| self.position(&p)),
                c.position,
                c.channel_id,
            )
        });
        list
    }

    fn position(&self, id: &ChannelId) -> u32 {
        self.channels.get(id).map_or(0, |c| c.position)
    }

    /// Takes a channel object from an event. The host fills `voice_participants` and
    /// `head_seq` only in `sync.snapshot` (§8.2, §8.12), so an event's object without them
    /// keeps the cached ones: replacing them would empty a voice channel's roster for everyone
    /// but its next joiner.
    fn channel_changed(&mut self, mut c: Channel) {
        if let Some(old) = self.channels.get_mut(&c.channel_id) {
            if c.voice_participants.is_none() {
                c.voice_participants = old.voice_participants.take();
            }
            if c.head_seq.is_none() {
                c.head_seq = old.head_seq;
            }
        }
        self.channels.insert(c.channel_id, c);
    }

    /// Puts a participant in a voice channel's roster, without its key material.
    fn voice_set(&mut self, channel: ChannelId, p: &VoiceParticipant) {
        let Some(c) = self.channels.get_mut(&channel) else {
            return;
        };
        let list = c.voice_participants.get_or_insert_with(Vec::new);
        list.retain(|q| q.member_id != p.member_id);
        let mut p = p.clone();
        p.key_package = None;
        p.member_public_key = None;
        list.push(p);
    }

    /// Takes one snapshot item; a DM the cache did not know yet is returned.
    pub(crate) fn absorb(&mut self, item: SnapshotItem) -> Option<crate::dm::DmChannel> {
        match item {
            SnapshotItem::Channel(c) => {
                // DM: a DM is never one of the visible channels; it goes to `dms`.
                if let Some(dm) = crate::dm::DmChannel::from_channel(&c) {
                    return self
                        .dms
                        .insert(dm.channel_id, dm.clone())
                        .is_none()
                        .then_some(dm);
                }
                self.channels.insert(c.channel_id, *c);
            }
            SnapshotItem::Role(r) => {
                self.roles.insert(r.role_id, r);
            }
            SnapshotItem::Community(c) => {
                self.profile = Some(c.profile);
                self.members.insert(c.member.member_id, c.member);
            }
            // A catalogue page: the page as a whole is taken by `expressions_page`.
            SnapshotItem::Expression(_) => {}
        }
        None
    }

    /// Applies one event; message, reaction, signal and report events change nothing here.
    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::CommunityUpdated(p) => self.profile = Some(p.clone()),
            Event::ChannelCreated(c) => {
                if crate::dm::DmChannel::from_channel(&c.channel).is_none() {
                    self.channel_changed(c.channel.clone());
                }
            }
            // DM: opened (by either side) and closed for this member.
            Event::DmCreated(c) => {
                if let Some(dm) = crate::dm::DmChannel::from_channel(c) {
                    self.dms.insert(dm.channel_id, dm);
                }
            }
            Event::DmClosed(d) => {
                self.dms.remove(&d.channel_id);
            }
            // Requests between people are not cached; the driver tells them.
            Event::DmRequestCreated(_) | Event::DmRequestAccepted(_) | Event::DmRequestClosed(_) => {}
            Event::ChannelUpdated(c) => self.channel_changed((**c).clone()),
            Event::ChannelDeleted(d) => {
                self.channels.remove(&d.channel_id);
                self.unread.remove(&d.channel_id);
                self.unread_posts.remove(&d.channel_id);
                self.unread_mentions.remove(&d.channel_id);
                self.typing.remove(&d.channel_id); // typing
                self.typing_seq.remove(&d.channel_id);
            }
            Event::ChannelReordered(r) => {
                for p in &r.positions {
                    if let Some(c) = self.channels.get_mut(&p.channel_id) {
                        c.position = p.position;
                        c.parent_id = p.parent_id;
                    }
                }
            }
            Event::RoleCreated(r) | Event::RoleUpdated(r) => {
                self.roles.insert(r.role_id, r.clone());
            }
            Event::RoleDeleted(d) => {
                self.roles.remove(&d.role_id);
                for m in self.members.values_mut() {
                    m.role_ids.retain(|id| *id != d.role_id);
                }
            }
            Event::RoleReordered(r) => {
                for p in &r.positions {
                    if let Some(role) = self.roles.get_mut(&p.role_id) {
                        role.position = p.position;
                    }
                }
            }
            Event::MemberRolesUpdated(u) => {
                if let Some(m) = self.members.get_mut(&u.member_id) {
                    m.role_ids.clone_from(&u.role_ids);
                }
            }
            Event::MemberTimedOut(t) => {
                if let Some(m) = self.members.get_mut(&t.member_id) {
                    m.timeout_until = t.until;
                }
            }
            Event::MemberJoined(m) | Event::MemberUpdated(m) | Event::MembershipRequested(m) => {
                self.members.insert(m.member_id, m.clone());
            }
            Event::MembershipUpdated(u) => {
                if let Some(m) = self.members.get_mut(&u.member_id) {
                    m.state = Some(u.state);
                }
            }
            Event::MemberLeft(l) => {
                self.members.remove(&l.member_id);
            }
            Event::MessageCreated(_)
            | Event::MessageUpdated(_)
            | Event::MessageDeleted(_)
            | Event::MessagesBulkDeleted(_)
            | Event::ReactionAdded(_)
            | Event::ReactionRemoved(_)
            | Event::DescriptorUpdated(_)
            | Event::MemberRemoved(_)
            | Event::AdmissionPolicyUpdated(_)
            | Event::LockdownUpdated(_)
            | Event::ReportCreated(_)
            | Event::ReportUpdated(_)
            | Event::SignalTyping(_)
            | Event::SignalPresence(_)
            | Event::SyncResumeHint(_)
            | Event::AttachmentUpdated(_)
            | Event::VoiceSignal(_)
            | Event::VoiceKeys(_)
            | Event::VoiceKeysRequest(_)
            // Unread counts come from the session's cursors (`Driver::note_unread`).
            | Event::ChannelActivity(_)
            | Event::InteractionCreated(_)
            | Event::InteractionMessage(_)
            | Event::InteractionModal(_)
            | Event::InteractionAutocomplete(_)
            | Event::InteractionFailed(_)
            // Pins live with the messages, which the cache does not keep.
            | Event::PinsUpdated(_)
            // Moderation and invitations: `member.removed`/`member.left` carry the cache's
            // part; these are for moderators' views.
            | Event::MemberBanned(_)
            | Event::MemberUnbanned(_)
            | Event::InviteCreated(_)
            | Event::InviteUsed(_)
            // Owner and manager views, listed on demand (`command.permissions.get`,
            // `automod.rules.list`).
            | Event::CommandPermissionsUpdated(_)
            | Event::SafetyAlert(_)
            | Event::E2eeCommitted(_)
            | Event::E2eeWelcome(_)
            | Event::E2eeKeyPackagesLow(_)
            | Event::E2eeRosterDue(_)
            | Event::AutomodRulesUpdated(_)
            | Event::AutomodAlert(_) => {}
            Event::BotUpdated(card) => {
                self.bots.insert(card.bot_id, (**card).clone());
            }
            Event::BotRemoved(r) => {
                self.bots.remove(&r.bot_id);
                self.commands.retain(|_, c| c.bot_id != Some(r.bot_id));
            }
            Event::CommandUpdated(u) => self.set_commands(u.bot_id, &u.commands),
            Event::ExpressionCreated(c) | Event::ExpressionUpdated(c) => self.expression_changed(c),
            Event::ExpressionDeleted(d) => self.expression_deleted(d),
            Event::VoiceJoined(j) => self.voice_set(j.channel_id, &j.participant),
            Event::VoiceUpdated(u) => self.voice_set(u.channel_id, &u.participant),
            Event::VoiceLeft(l) => {
                if let Some(list) = self
                    .channels
                    .get_mut(&l.channel_id)
                    .and_then(|c| c.voice_participants.as_mut())
                {
                    list.retain(|p| p.voice_session != l.voice_session);
                }
            }
        }
    }
}
