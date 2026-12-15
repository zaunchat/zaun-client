//! Communities, channels, members, roles and messages as objects that act for themselves:
//! `message.reply("pong")`, `channel.send("hi")`, `member.kick(…)`,
//! `channel.join()`. Each is a cheap handle (the [`Client`] and ids); what it reports comes
//! from the cache when asked, so a handle kept for later sees later changes.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::command::member::Banned;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::{
    Attachment as AttachmentData, Channel as ChannelData, Embed, Member as MemberData, Mentions,
    MessageKind, Role as RoleData, VoiceParticipant,
};
use zaun_community_protocol::ids::{
    AttachmentId, ChannelId, CommunityId, HostId, MemberId, MessageId, RoleId,
};
use zaun_community_protocol::keys::PublicKey;
use zaun_community_protocol::model::ChannelKind;
use zeroize::Zeroizing;

use crate::api::HandOff;
use crate::cache::CommunityData;
use crate::client::Client;
use crate::compose::{EditMessage, MessageOptions};
use crate::error::{Error, Result};
use crate::owner::RecoveryStatus;
use crate::voice::{VoiceOptions, VoiceSession};

/// A community this client belongs to (or did: a handle outlives a leave).
#[derive(Clone)]
pub struct Community {
    pub(crate) client: Client,
    pub(crate) id: CommunityId,
}

impl fmt::Debug for Community {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Community").field(&self.id).finish()
    }
}

impl PartialEq for Community {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Community {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> CommunityId {
        self.id
    }

    /// Repairs this community's connection now ([`Client::repair_connection`]).
    ///
    /// # Errors
    /// Not connected to it, or the client stopped.
    pub fn repair_connection(&self) -> Result<()> {
        self.client.repair_connection(self.id)
    }

    /// How this community's connection is doing ([`Client::connection_details`]).
    ///
    /// # Errors
    /// The client stopped.
    pub fn connection_details(&self) -> Result<Option<crate::ConnectionDetails>> {
        self.client.connection_details(self.id)
    }

    /// A copy of the cache: the whole community as plain data, or `None` when this client
    /// does not belong to it (any more).
    #[must_use]
    pub fn data(&self) -> Option<CommunityData> {
        self.client.data(&self.id)
    }

    /// `f` over the cache, without copying it; `None` when this client does not belong to
    /// the community (any more).
    pub(crate) fn read<T>(&self, f: impl FnOnce(&CommunityData) -> T) -> Option<T> {
        self.client.read(&self.id, f)
    }

    /// Its name, from the descriptor the host's welcome proved (empty before).
    #[must_use]
    pub fn name(&self) -> String {
        self.read(|c| c.name.clone()).unwrap_or_default()
    }

    /// Its description, from the same descriptor.
    #[must_use]
    pub fn description(&self) -> Option<String> {
        self.read(|c| c.description.clone()).flatten()
    }

    /// Whether this client owns it.
    #[must_use]
    pub fn is_owner(&self) -> bool {
        self.read(|c| c.is_owner).unwrap_or(false)
    }

    /// This client's member id in it.
    fn my_id(&self) -> Option<MemberId> {
        self.read(|c| c.me)
    }

    /// This client as a member of it.
    #[must_use]
    pub fn me(&self) -> Option<Member> {
        self.my_id().map(|me| self.member(me))
    }

    /// Its channels and categories this member can see, in order.
    #[must_use]
    pub fn channels(&self) -> Vec<Channel> {
        let ids = self.read(|c| {
            let list = c.ordered_channels().into_iter();
            list.map(|ch| ch.channel_id).collect::<Vec<_>>()
        });
        ids.unwrap_or_default()
            .into_iter()
            .map(|id| self.channel(id))
            .collect()
    }

    /// The first channel named `name` (names are not unique).
    #[must_use]
    pub fn channel_by_name(&self, name: &str) -> Option<Channel> {
        let id = self.read(|c| {
            let mut list = c.ordered_channels().into_iter();
            list.find(|ch| ch.name == name).map(|ch| ch.channel_id)
        });
        id.flatten().map(|id| self.channel(id))
    }

    /// The channel `id`, known to the cache or not.
    #[must_use]
    pub fn channel(&self, id: ChannelId) -> Channel {
        Channel {
            community: self.clone(),
            id,
        }
    }

    /// Its roles, highest first.
    #[must_use]
    pub fn roles(&self) -> Vec<Role> {
        let ids = self.read(|c| ordered_roles(c).map(|r| r.role_id).collect::<Vec<_>>());
        ids.unwrap_or_default()
            .into_iter()
            .map(|id| self.role(id))
            .collect()
    }

    /// The first role named `name`.
    #[must_use]
    pub fn role_by_name(&self, name: &str) -> Option<Role> {
        let id = self.read(|c| ordered_roles(c).find(|r| r.name == name).map(|r| r.role_id));
        id.flatten().map(|id| self.role(id))
    }

    /// The role `id`, known to the cache or not.
    #[must_use]
    pub fn role(&self, id: RoleId) -> Role {
        Role {
            community: self.clone(),
            id,
        }
    }

    /// The members the cache has heard of; [`fetch_members`](Self::fetch_members) loads them
    /// all.
    #[must_use]
    pub fn members(&self) -> Vec<Member> {
        let ids = self.read(|c| c.members.keys().copied().collect::<Vec<_>>());
        ids.unwrap_or_default()
            .into_iter()
            .map(|m| self.member(m))
            .collect()
    }

    /// The member `id`, known to the cache or not.
    #[must_use]
    pub fn member(&self, id: MemberId) -> Member {
        Member {
            community: self.clone(),
            id,
        }
    }

    /// Loads every member into the cache.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn fetch_members(&self) -> Result<Vec<Member>> {
        self.client.fetch_members(self.id)?;
        Ok(self.members())
    }

    /// Loads the members of `ids` the cache does not hold yet (`member.get_many`, zaun-host
    /// 0.11.0): the authors and mentions on screen, without loading everyone. Returns those
    /// it loaded.
    ///
    /// # Errors
    /// The host refused (an older host: `UNSUPPORTED_COMMAND`) or did not answer.
    pub fn fetch_members_by_id(&self, ids: &[MemberId]) -> Result<Vec<Member>> {
        let loaded = self.client.fetch_members_by_id(self.id, ids)?;
        Ok(loaded.into_iter().map(|m| self.member(m)).collect())
    }

    /// The members whose display name starts with `query` (ignoring case), at most `limit`,
    /// as the host finds them, loaded into the cache.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn search_members(&self, query: &str, limit: u32) -> Result<Vec<Member>> {
        let ids = self.client.search_members(self.id, query, limit)?;
        Ok(ids.into_iter().map(|m| self.member(m)).collect())
    }

    /// How many members the community has (admitted, bots included), as the host last said
    /// (zaun-host 0.11.0); `None` before, or from an older host.
    #[must_use]
    pub fn member_count(&self) -> Option<u32> {
        self.read(|c| c.member_count).flatten()
    }

    /// Makes a channel of `kind` named `name`.
    ///
    /// # Errors
    /// The host refused (no `MANAGE_CHANNELS`) or did not answer.
    pub fn create_channel(&self, name: &str, kind: ChannelKind) -> Result<Channel> {
        let made = self.client.create_channel(self.id, name, kind, None)?;
        Ok(self.keep_channel(made))
    }

    /// Makes a channel of `kind` named `name` inside the category `parent`.
    ///
    /// # Errors
    /// As [`create_channel`](Self::create_channel).
    pub fn create_channel_in(
        &self,
        parent: &Channel,
        name: &str,
        kind: ChannelKind,
    ) -> Result<Channel> {
        let made = self
            .client
            .create_channel(self.id, name, kind, Some(parent.id))?;
        Ok(self.keep_channel(made))
    }

    /// Makes a role named `name` with `permissions`.
    ///
    /// # Errors
    /// The host refused (no `MANAGE_ROLES`, or permissions this member lacks) or did not
    /// answer.
    pub fn create_role(&self, name: &str, permissions: Permissions) -> Result<Role> {
        let made = self.client.create_role(self.id, name, permissions)?;
        let id = made.role_id;
        self.client.with_cache(|cache| {
            if let Some(c) = cache.get_mut(&self.id) {
                c.roles.entry(id).or_insert(made);
            }
        });
        Ok(self.role(id))
    }

    /// Makes an invitation link for `max_uses` joins (0: no limit), expiring after
    /// `expires_in` if given. The link is a secret: give it only to who should join.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn create_invite(&self, max_uses: u32, expires_in: Option<Duration>) -> Result<String> {
        self.client
            .create_invite(self.id, max_uses, expires_in.map(|d| d.as_secs()))
    }

    /// Leaves the community (the owner cannot). Once the host accepts, it is forgotten here:
    /// its state and member key leave the store, [`Event::CommunityDelete`](crate::Event)
    /// follows with `RemovalReason::Left`, and a later [`Client::join`](crate::Client::join)
    /// of it starts afresh.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn leave(&self) -> Result<()> {
        self.client.leave(self.id)
    }

    /// As the owner, hands the community to the host at `host_address` whose key is
    /// `host_key`; see [`HandOff`].
    ///
    /// # Errors
    /// This client does not hold the root key, the host refused, or no answer came.
    pub fn hand_off(&self, host_address: &str, host_key: PublicKey) -> Result<HandOff> {
        self.client.hand_off(self.id, host_address, host_key)
    }

    /// Bans up to 100 members at once, as after a raid ([`Community::members_joined_after`]
    /// finds them): each is checked separately, and the answer lists who was banned and who
    /// was refused, and why. Their messages of the last `delete_messages` go too.
    ///
    /// # Errors
    /// The host refused the command (no `BAN_MEMBERS`, more than 100) or did not answer.
    pub fn ban_members(
        &self,
        members: &[MemberId],
        reason: Option<&str>,
        delete_messages: Duration,
    ) -> Result<Banned> {
        self.client
            .ban_many(self.id, members, reason, delete_messages.as_secs(), true)
    }

    /// The members who joined after `since_ms` (ms since the epoch), oldest first, loaded into
    /// the cache: who came in a raid. A lockdown's `restrict_expensive` spares holders of
    /// `BAN_MEMBERS` and `MANAGE_SAFETY`.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn members_joined_after(&self, since_ms: u64) -> Result<Vec<Member>> {
        let list = self.client.joined_after(self.id, since_ms)?;
        Ok(list.into_iter().map(|m| self.member(m.member_id)).collect())
    }

    /// Follows the community to the host the owner named, when no descriptor update arrived.
    ///
    /// # Errors
    /// The new host refused this member, or a timeout.
    pub fn follow(&self, host_address: &str, host_key: PublicKey) -> Result<HostId> {
        self.client.follow(self.id, host_address, host_key)
    }

    /// As the owner: whether this device holds the community's recovery key, and when it was
    /// last exported. While `exported_at` is `None`, ask the user to export it.
    #[must_use]
    pub fn recovery_status(&self) -> RecoveryStatus {
        self.client.recovery_status(self.id)
    }

    /// As the owner, the recovery key as text, to keep offline and apart from this device
    /// (`zaun-recovery-v1.<community>.<next_root_hash>.<secret>`). It is the only way to
    /// replace a lost or stolen root key ([`recover_root`](Self::recover_root)); losing both
    /// keys is final. Records that it was exported.
    ///
    /// # Errors
    /// This device does not hold it (never, or forgotten), or the store failed.
    pub fn export_recovery_key(&self) -> Result<Zeroizing<String>> {
        self.client.export_recovery_key(self.id)
    }

    /// As the owner, deletes the recovery key from this device, so a thief of this device
    /// cannot rotate the root. Refused unless it was exported, or `force`. Rotating then needs
    /// its exported text.
    ///
    /// # Errors
    /// Never exported (without `force`), or the store failed.
    pub fn forget_recovery_key(&self, force: bool) -> Result<()> {
        self.client.forget_recovery_key(self.id, force)
    }

    /// As the owner, rotates the root key to the recovery key (specification §4.6): with the
    /// exported `recovery` text, or the key this device holds when `None`. The recovery key
    /// becomes the root key and signs the next descriptor revision and the current
    /// delegation again; a fresh recovery key is made and kept here, not yet exported. This
    /// recovers a lost or stolen root key (every descriptor the old one signs is superseded)
    /// and replaces one for any other reason. Answers the revision published.
    ///
    /// # Errors
    /// Not this community's recovery key, the community is not ready, or the host refused.
    pub fn recover_root(&self, recovery: Option<&str>) -> Result<u64> {
        self.client.recover_root(self.id, recovery)
    }

    /// As the owner, approves the export bundle whose manifest hash `zaun-host export`
    /// printed (base64url): the JSON `{"bytes": …, "sig": …}` signed by the root key, for the
    /// new host's `zaun-host import --approval FILE`. Nothing is stored or sent.
    ///
    /// # Errors
    /// Not a manifest hash, or this device does not hold the root key.
    pub fn approve_export(&self, manifest_hash: &str) -> Result<String> {
        self.client.approve_export(self.id, manifest_hash)
    }

    /// The host's answer to a creation, kept until its event brings the same.
    fn keep_channel(&self, made: ChannelData) -> Channel {
        let id = made.channel_id;
        self.client.with_cache(|cache| {
            if let Some(c) = cache.get_mut(&self.id) {
                c.channels.entry(id).or_insert(made);
            }
        });
        self.channel(id)
    }

    /// This member's voice channels.
    #[must_use]
    pub fn voice_channels(&self) -> Vec<Channel> {
        self.channels()
            .into_iter()
            .filter(Channel::is_voice)
            .collect()
    }
}

/// Roles highest first (a stable sort, so equal positions keep id order).
fn ordered_roles(c: &CommunityData) -> impl Iterator<Item = &RoleData> {
    let mut roles: Vec<&RoleData> = c.roles.values().collect();
    roles.sort_by_key(|r| std::cmp::Reverse(r.position));
    roles.into_iter()
}

impl fmt::Display for Community {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// A channel or category of a community.
#[derive(Clone)]
pub struct Channel {
    pub(crate) community: Community,
    pub(crate) id: ChannelId,
}

impl fmt::Debug for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Channel").field(&self.id).finish()
    }
}

impl PartialEq for Channel {
    fn eq(&self, other: &Self) -> bool {
        (self.community.id, self.id) == (other.community.id, other.id)
    }
}

impl Channel {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> ChannelId {
        self.id
    }

    /// The community it belongs to.
    #[must_use]
    pub const fn community(&self) -> &Community {
        &self.community
    }

    /// The cache's copy, or `None` when the cache does not have it (any more).
    #[must_use]
    pub fn data(&self) -> Option<ChannelData> {
        self.read(Clone::clone)
    }

    /// `f` over the cache's copy, without copying it.
    fn read<T>(&self, f: impl FnOnce(&ChannelData) -> T) -> Option<T> {
        self.community
            .read(|c| c.channels.get(&self.id).map(f))
            .flatten()
    }

    /// Its name (empty when the cache does not have it).
    #[must_use]
    pub fn name(&self) -> String {
        self.read(|c| c.name.clone()).unwrap_or_default()
    }

    /// Text when the cache does not have it.
    #[must_use]
    pub fn kind(&self) -> ChannelKind {
        self.read(|c| c.kind).unwrap_or(ChannelKind::Text)
    }

    /// Whether it is end-to-end encrypted: only the members who may view it can read its
    /// messages, not the community's host. Fixed when the channel is created.
    #[must_use]
    pub fn is_encrypted(&self) -> bool {
        self.read(|c| c.encrypted).unwrap_or(false)
    }

    /// Its topic.
    #[must_use]
    pub fn topic(&self) -> Option<String> {
        self.read(|c| c.topic.clone()).flatten()
    }

    /// The category it is in.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        let parent = self.read(|c| c.parent_id).flatten();
        parent.map(|id| self.community.channel(id))
    }

    /// Whether it is a voice (or stage) channel.
    #[must_use]
    pub fn is_voice(&self) -> bool {
        matches!(self.kind(), ChannelKind::Voice | ChannelKind::Stage)
    }

    /// Whether it is a category.
    #[must_use]
    pub fn is_category(&self) -> bool {
        self.kind() == ChannelKind::Category
    }

    /// Unread: events the host reported above this client's cursor (specification §10.5).
    /// While another channel is viewed ([`Client::set_viewing`]), the host sends this
    /// channel's events only as `channel.activity` digests (and its mentions at once);
    /// viewing it reads them and brings this back to 0.
    #[must_use]
    pub fn unread(&self) -> u64 {
        self.community.read(|c| c.unread_in(&self.id)).unwrap_or(0)
    }

    /// Unread posts: new messages by other members the host counted while another channel
    /// was viewed (`activity.counts`, a host after zaun-host 0.11.0; 0 from an older one),
    /// for a badge that counts messages rather than [`Channel::unread`]'s events. Viewing
    /// the channel reads them and brings this back to 0. A hint: a lost digest loses its
    /// count.
    #[must_use]
    pub fn unread_posts(&self) -> u64 {
        self.community
            .read(|c| c.unread_posts_in(&self.id))
            .unwrap_or(0)
    }

    /// Of [`Channel::unread_posts`], those that mention this member. Each such message also
    /// came at once ([`Event::Message`](crate::Event::Message)), so notify from that.
    #[must_use]
    pub fn unread_mentions(&self) -> u64 {
        self.community
            .read(|c| c.unread_mentions_in(&self.id))
            .unwrap_or(0)
    }

    /// A voice channel's capacity: its `user_limit` capped by the host's `mesh_max`
    /// (specification §8.12; see [`CommunityData::voice_capacity`]). `None` for another kind.
    #[must_use]
    pub fn voice_capacity(&self) -> Option<u32> {
        self.community
            .read(|c| c.voice_capacity(&self.id))
            .flatten()
    }

    /// A voice channel's Opus bitrate in bits per second (specification §8.12): every
    /// participant encodes its audio at it. The host's default when no manager set one; `None`
    /// for another kind, or when the cache does not have the channel.
    #[must_use]
    pub fn bitrate(&self) -> Option<u32> {
        self.read(|c| c.bitrate).flatten()
    }

    /// Posts a message: text (`channel.send("hi")`), or [`MessageOptions`] with embeds,
    /// files, stickers and the message it answers. An embed's pictures and the files are
    /// uploaded first, each once, over this member's post-quantum connection to the host.
    ///
    /// # Errors
    /// A broken embed, more than 10 files and pictures, or stickers that are not three or
    /// fewer distinct stickers of this community ([`Error::Protocol`], before anything is
    /// uploaded); embeds to a host that does not keep them
    /// ([`Error::Unsupported`]); a failed upload; or the host refused (no `SEND_MESSAGES`,
    /// `EMBED_LINKS` or `ATTACH_FILES`, slowmode, too long) or did not answer.
    pub fn send(&self, options: impl Into<MessageOptions>) -> Result<Message> {
        let o = options.into();
        let (sent, embeds) = self.community.client.post(self.community.id, self.id, &o)?;
        let mentions = o.mentions.clone().unwrap_or_default();
        let mut message = self.sent(&sent, o.content, o.reply_to, mentions, embeds);
        message.stickers = o.stickers;
        Ok(message)
    }

    /// Posts like [`send`](Self::send) but returns at once with the message as it will look,
    /// so it can be shown before the host answers (it takes a relay round trip or two). The
    /// outcome comes as [`Event::MessageSent`](crate::Event::MessageSent) or
    /// [`Event::MessageSendFailed`](crate::Event::MessageSendFailed) with the same
    /// [`pending`](PendingMessage::pending) number. Text posts keep their order; a post
    /// with files uploads them first and may land after text sent later.
    ///
    /// A post without files or pictures (text, a reply, mentions, stickers) goes through the
    /// outbox ([`Client::outbox`](crate::Client::outbox)): it is stored before it leaves,
    /// waits while the community is not connected, survives a restart of the app, and is
    /// sent again with the same request id until the host answers, so it is posted once. One
    /// the host refuses for good stays there, failed, until it is retried or discarded. Files
    /// and pictures are uploaded first, from bytes the outbox does not keep, so such a post
    /// does not go through it.
    ///
    /// # Errors
    /// What [`send`](Self::send) refuses before anything leaves (a broken embed, too many
    /// files, stickers not of this community, a host without embeds), not yet a member, or
    /// the client stopped.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn send_pending(&self, options: impl Into<MessageOptions>) -> Result<PendingMessage> {
        let o = options.into();
        let author = self.community.my_id().ok_or(Error::UnknownCommunity)?;
        let pending = crate::outbox::new_pending();
        let shown = PendingMessage {
            pending,
            channel: self.clone(),
            author,
            content: o.content.clone(),
            reply_to: o.reply_to,
            created_at: self.community.client.now_ms(),
        };
        let post = crate::driver::PendingPost {
            pending,
            channel: self.id,
            author,
            content: o.content.clone(),
            embeds: Vec::new(),
            reply_to: o.reply_to,
            mentions: o.mentions.clone().unwrap_or_default(),
            stickers: o.stickers.clone(),
        };
        self.community
            .client
            .post_pending(self.community.id, self.id, o, post)?;
        Ok(shown)
    }

    /// Posts `content` with the files at `paths` attached (each uploaded first, over this
    /// member's post-quantum connection to the host).
    ///
    /// # Errors
    /// A file the host would not take (too large, a file server it does not use), a failed
    /// upload, or as [`send`](Self::send).
    pub fn send_files(&self, content: &str, paths: &[impl AsRef<Path>]) -> Result<Message> {
        let client = &self.community.client;
        let mut ids: Vec<AttachmentId> = Vec::new();
        for p in paths {
            let options = crate::UploadOptions::new();
            ids.push(client.upload(self.community.id, self.id, p, &options)?);
        }
        let sent = client.send_with_attachments(self.community.id, self.id, content, &ids)?;
        Ok(self.sent(
            &sent,
            content.to_owned(),
            None,
            Mentions::default(),
            Vec::new(),
        ))
    }

    /// Uploads the file at `path` for a post in this channel, as `options` say (relay-only
    /// unless kept, with media hints), and returns its id once the host has it: post it with
    /// [`MessageOptions`] naming [`Picture::Attachment`](crate::Picture::Attachment) of it, before it expires.
    ///
    /// # Errors
    /// As [`send_files`](Self::send_files), or a hint out of bounds ([`Error::Protocol`]).
    pub fn upload(
        &self,
        path: impl AsRef<Path>,
        options: &crate::UploadOptions,
    ) -> Result<AttachmentId> {
        let client = &self.community.client;
        client.upload(self.community.id, self.id, path, options)
    }

    /// Up to `limit` messages before sequence `before` (the newest without it), oldest first.
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`) or did not answer.
    pub fn messages(&self, before: Option<u64>, limit: u32) -> Result<Vec<Message>> {
        self.page(before, None, limit)
    }

    /// Up to `limit` messages after sequence `after` (the oldest above it), oldest first: to
    /// read on towards the newest from a window ([`history_around`](Self::history_around)).
    ///
    /// # Errors
    /// As [`messages`](Self::messages).
    pub fn messages_after(&self, after: u64, limit: u32) -> Result<Vec<Message>> {
        self.page(None, Some(after), limit)
    }

    /// About `limit` messages (2 to [`AROUND_MAX`](crate::AROUND_MAX)) around sequence
    /// `sequence`, oldest first, to open the channel at it (a search hit, a reply): half at
    /// and below it, the rest above, and more below when the channel ends sooner. Says
    /// whether more exist either way (read on with [`messages`](Self::messages) before the
    /// first and [`messages_after`](Self::messages_after) after the last) and whether the
    /// message was there: one deleted, or at or below the member's floor, is not, and the
    /// window then starts at the oldest message it may read.
    ///
    /// # Errors
    /// The host refused (no `READ_MESSAGE_HISTORY`; a lockdown's `restrict_expensive` line,
    /// `FORBIDDEN{reason:"lockdown"}`) or did not answer.
    pub fn history_around(
        &self,
        sequence: u64,
        limit: u32,
    ) -> Result<crate::HistoryWindow<Message>> {
        let window =
            self.community
                .client
                .history_around(self.community.id, self.id, sequence, limit)?;
        Ok(window.map(|m| self.message_of(m)))
    }

    fn page(&self, before: Option<u64>, after: Option<u64>, limit: u32) -> Result<Vec<Message>> {
        let page = message::History {
            before,
            after,
            limit,
        };
        let page = self
            .community
            .client
            .history(self.community.id, self.id, page)?;
        Ok(page
            .messages
            .into_iter()
            .map(|m| self.message_of(m))
            .collect())
    }

    /// A message of `message.history` as this channel's.
    pub(crate) fn message_of(
        &self,
        m: zaun_community_protocol::command::object::Message,
    ) -> Message {
        Message {
            channel: self.clone(),
            id: m.message_id,
            sequence: m.sequence,
            author: m.author_id,
            content: m.content,
            embeds: m.embeds,
            components: m.components,
            flags: m.flags,
            interaction: m.interaction_metadata.map(|b| *b),
            reply_to: m.reply_to,
            mentions: m.mentions,
            attachments: m.attachments,
            stickers: m.sticker_ids,
            kind: m.kind,
            reference: m.reference,
            pinned: m.pinned,
            timestamp: m.created_at,
        }
    }

    /// Deletes the channel or category.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn delete(&self) -> Result<()> {
        self.community
            .client
            .delete_channel(self.community.id, self.id)
    }

    /// Who is in this voice channel now (no key material).
    #[must_use]
    pub fn participants(&self) -> Vec<VoiceParticipant> {
        self.read(|c| c.voice_participants.clone())
            .flatten()
            .unwrap_or_default()
    }

    /// Joins this voice channel: relayed through the host's TURN server, every frame sealed
    /// end to end. See [`VoiceSession`]. The default options carry no consent, so this is
    /// refused with [`Error::VoiceConsent`] naming the host's `ice_policy`: ask the user
    /// ([`consent_text`](crate::consent_text)) and join with
    /// [`join_with`](Self::join_with) and [`VoiceOptions::consent`].
    ///
    /// # Errors
    /// Not a voice channel, already in voice in this community, no consent for the host's
    /// media policy, a policy this client does not accept, no relay to be had, or the host
    /// refused.
    pub fn join(&self) -> Result<VoiceSession> {
        self.join_with(VoiceOptions::default())
    }

    /// [`join`](Self::join) with `options` (the user's consent, a direct path, joining muted or
    /// deafened).
    ///
    /// # Errors
    /// As [`join`](Self::join).
    pub fn join_with(&self, options: VoiceOptions) -> Result<VoiceSession> {
        if self
            .read(|c| c.kind)
            .is_some_and(|k| !matches!(k, ChannelKind::Voice | ChannelKind::Stage))
        {
            return Err(Error::Voice("not a voice channel".into()));
        }
        self.community
            .client
            .join_voice(self.community.id, self.id, options)
    }

    /// The message just posted, as the host's receipt and what was sent say. Its
    /// attachments are not at hand (only their ids were), so it lists none.
    fn sent(
        &self,
        sent: &message::Sent,
        content: String,
        reply_to: Option<MessageId>,
        mentions: Mentions,
        embeds: Vec<Embed>,
    ) -> Message {
        Message {
            channel: self.clone(),
            id: sent.message_id,
            sequence: sent.sequence,
            author: self
                .community
                .my_id()
                .unwrap_or_else(|| MemberId::from_bytes([0; 16])),
            content,
            embeds,
            components: Vec::new(),
            flags: 0,
            interaction: None,
            reply_to,
            mentions,
            attachments: Vec::new(),
            stickers: Vec::new(),
            kind: MessageKind::Default,
            reference: None,
            pinned: false,
            timestamp: sent.timestamp,
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.name())
    }
}

/// A post on its way ([`Channel::send_pending`]): what to show until the host answers.
#[derive(Debug, Clone)]
pub struct PendingMessage {
    /// This client's number for it, named again by the outcome event.
    pub pending: u64,
    /// Where it was posted.
    pub channel: Channel,
    /// This member.
    pub author: MemberId,
    /// Its text.
    pub content: String,
    /// The message it answers, if any.
    pub reply_to: Option<MessageId>,
    /// When it was posted here, ms since the Unix epoch (the host's time comes with it).
    pub created_at: u64,
}

/// A member of a community.
#[derive(Clone)]
pub struct Member {
    pub(crate) community: Community,
    pub(crate) id: MemberId,
}

impl fmt::Debug for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Member").field(&self.id).finish()
    }
}

impl PartialEq for Member {
    fn eq(&self, other: &Self) -> bool {
        (self.community.id, self.id) == (other.community.id, other.id)
    }
}

impl Member {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> MemberId {
        self.id
    }

    /// The community it belongs to.
    #[must_use]
    pub const fn community(&self) -> &Community {
        &self.community
    }

    /// The cache's copy, or `None` before the cache heard of this member
    /// ([`Community::fetch_members`]).
    #[must_use]
    pub fn data(&self) -> Option<MemberData> {
        self.read(Clone::clone)
    }

    /// `f` over the cache's copy, without copying it.
    fn read<T>(&self, f: impl FnOnce(&MemberData) -> T) -> Option<T> {
        self.community
            .read(|c| c.members.get(&self.id).map(f))
            .flatten()
    }

    /// Their name in this community.
    #[must_use]
    pub fn display_name(&self) -> String {
        self.read(|m| m.display_name.clone()).unwrap_or_default()
    }

    /// Whether this member is this client.
    #[must_use]
    pub fn is_me(&self) -> bool {
        self.community.my_id() == Some(self.id)
    }

    /// Their roles.
    #[must_use]
    pub fn roles(&self) -> Vec<Role> {
        let ids = self.read(|m| m.role_ids.clone()).unwrap_or_default();
        ids.into_iter().map(|r| self.community.role(r)).collect()
    }

    /// When a timeout ends, ms since the epoch; `None` when not timed out.
    #[must_use]
    pub fn timed_out_until(&self) -> Option<u64> {
        let until = self.read(|m| m.timeout_until).flatten()?;
        (until > self.community.client.now_ms()).then_some(until)
    }

    /// What this member may do in the community, or in `channel`, as the cache sees it; the
    /// host still decides.
    #[must_use]
    pub fn permissions(&self, channel: Option<&Channel>) -> Permissions {
        let now = self.community.client.now_ms();
        self.community
            .read(|c| c.permissions(&self.id, channel.map(|ch| &ch.id), now))
            .flatten()
            .map_or(Permissions::empty(), |r| r.effective)
    }

    /// Whether this member has `permission` (in `channel`), as the cache sees it.
    #[must_use]
    pub fn can(&self, permission: Permissions, channel: Option<&Channel>) -> bool {
        let now = self.community.client.now_ms();
        self.community
            .read(|c| c.can(&self.id, channel.map(|ch| &ch.id), permission, now))
            .unwrap_or(false)
    }

    /// Gives this member `role`.
    ///
    /// # Errors
    /// The host refused (no `MANAGE_ROLES`, or a role above this member's) or did not answer.
    pub fn add_role(&self, role: &Role) -> Result<()> {
        self.set_roles(&[role], &[])
    }

    /// Takes `role` from this member.
    ///
    /// # Errors
    /// As [`add_role`](Self::add_role).
    pub fn remove_role(&self, role: &Role) -> Result<()> {
        self.set_roles(&[], &[role])
    }

    /// Adds and removes roles in one command.
    ///
    /// # Errors
    /// As [`add_role`](Self::add_role).
    pub fn set_roles(&self, add: &[&Role], remove: &[&Role]) -> Result<()> {
        let ids = |r: &[&Role]| r.iter().map(|r| r.id).collect::<Vec<_>>();
        self.community
            .client
            .set_roles(self.community.id, self.id, &ids(add), &ids(remove))
            .map(drop)
    }

    /// Removes this member; they may join again with a new invitation.
    ///
    /// # Errors
    /// The host refused (no `KICK_MEMBERS`, or a member above this one) or did not answer.
    pub fn kick(&self, reason: Option<&str>) -> Result<()> {
        self.community
            .client
            .kick(self.community.id, self.id, reason)
    }

    /// Removes this member and keeps them out.
    ///
    /// # Errors
    /// The host refused (no `BAN_MEMBERS`) or did not answer.
    pub fn ban(&self, reason: Option<&str>) -> Result<()> {
        self.community
            .client
            .ban(self.community.id, self.id, reason)
            .map(drop)
    }

    /// Times this member out for `duration`, or lifts it with `None`.
    ///
    /// # Errors
    /// The host refused (no `TIMEOUT_MEMBERS`) or did not answer.
    pub fn timeout(&self, duration: Option<Duration>, reason: Option<&str>) -> Result<()> {
        let client = &self.community.client;
        let until =
            duration.map(|d| client.now_ms() + u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        client
            .timeout(self.community.id, self.id, until, reason)
            .map(drop)
    }

    /// The fingerprint of this member's key (this client's own, or the one pinned on first
    /// sight), to compare out of band.
    #[must_use]
    pub fn fingerprint(&self) -> Option<String> {
        self.community
            .client
            .member_key_fingerprint(self.community.id, self.id)
    }
}

impl fmt::Display for Member {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display_name())
    }
}

/// A role of a community.
#[derive(Clone)]
pub struct Role {
    pub(crate) community: Community,
    pub(crate) id: RoleId,
}

impl fmt::Debug for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Role").field(&self.id).finish()
    }
}

impl PartialEq for Role {
    fn eq(&self, other: &Self) -> bool {
        (self.community.id, self.id) == (other.community.id, other.id)
    }
}

impl Role {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> RoleId {
        self.id
    }

    /// The community it belongs to.
    #[must_use]
    pub const fn community(&self) -> &Community {
        &self.community
    }

    /// The cache's copy, or `None` when the cache does not have it.
    #[must_use]
    pub fn data(&self) -> Option<RoleData> {
        self.read(Clone::clone)
    }

    /// `f` over the cache's copy, without copying it.
    fn read<T>(&self, f: impl FnOnce(&RoleData) -> T) -> Option<T> {
        self.community
            .read(|c| c.roles.get(&self.id).map(f))
            .flatten()
    }

    /// Its name (empty when the cache does not have it).
    #[must_use]
    pub fn name(&self) -> String {
        self.read(|r| r.name.clone()).unwrap_or_default()
    }

    /// Its permissions.
    #[must_use]
    pub fn permissions(&self) -> Permissions {
        self.read(|r| r.permissions).unwrap_or(Permissions::empty())
    }

    /// Deletes the role.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn delete(&self) -> Result<()> {
        self.community
            .client
            .delete_role(self.community.id, self.id)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.name())
    }
}

/// A message in a channel.
#[derive(Clone)]
pub struct Message {
    pub(crate) channel: Channel,
    pub(crate) id: MessageId,
    pub(crate) sequence: u64,
    pub(crate) author: MemberId,
    pub(crate) content: String,
    pub(crate) embeds: Vec<Embed>,
    pub(crate) components: Vec<zaun_community_protocol::command::object::Component>,
    pub(crate) flags: u32,
    pub(crate) interaction: Option<zaun_community_protocol::command::object::InteractionMetadata>,
    pub(crate) reply_to: Option<MessageId>,
    pub(crate) mentions: Mentions,
    pub(crate) attachments: Vec<AttachmentData>,
    pub(crate) stickers: Vec<zaun_community_protocol::ids::ExpressionId>,
    pub(crate) kind: MessageKind,
    pub(crate) reference: Option<MessageId>,
    pub(crate) pinned: bool,
    pub(crate) timestamp: u64,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("id", &self.id)
            .field("channel", &self.channel.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Message {
    fn eq(&self, other: &Self) -> bool {
        (self.channel == other.channel) && self.id == other.id
    }
}

impl Message {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> MessageId {
        self.id
    }

    /// Its text (empty when it has embeds or attachments instead).
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Its rich embeds. A picture names one of [`attachments`](Self::attachments)
    /// ([`attachment`](Self::attachment) finds it); nothing is fetched from elsewhere.
    #[must_use]
    pub fn embeds(&self) -> &[Embed] {
        &self.embeds
    }

    /// The channel it is in.
    #[must_use]
    pub const fn channel(&self) -> &Channel {
        &self.channel
    }

    /// The community it belongs to.
    #[must_use]
    pub const fn community(&self) -> &Community {
        &self.channel.community
    }

    /// Who wrote it.
    #[must_use]
    pub fn author(&self) -> Member {
        self.channel.community.member(self.author)
    }

    /// Whether this client wrote it.
    #[must_use]
    pub fn is_mine(&self) -> bool {
        self.channel.community.my_id() == Some(self.author)
    }

    /// Its position in the channel.
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// When the host accepted it, ms since the epoch.
    #[must_use]
    pub const fn timestamp(&self) -> u64 {
        self.timestamp
    }

    /// The message it answers.
    #[must_use]
    pub const fn reply_to(&self) -> Option<MessageId> {
        self.reply_to
    }

    /// Its files; [`Attachment::download`] fetches one.
    #[must_use]
    pub fn attachments(&self) -> Vec<Attachment> {
        self.attachments
            .iter()
            .map(|a| Attachment {
                message: self.clone(),
                data: a.clone(),
            })
            .collect()
    }

    /// One of its attachments, by id: an embed's picture, say.
    #[must_use]
    pub fn attachment(&self, id: AttachmentId) -> Option<Attachment> {
        self.attachments().into_iter().find(|a| a.id() == id)
    }

    /// Answers this message in its channel: text, or [`MessageOptions`].
    ///
    /// # Errors
    /// As [`Channel::send`].
    pub fn reply(&self, options: impl Into<MessageOptions>) -> Result<Self> {
        self.channel.send(options.into().reply_to(self.id))
    }

    /// Edits this message (one of this member's): new text (`message.edit("…")`), or an
    /// [`EditMessage`] that also replaces or removes the embeds or the mentions. Text not
    /// given stays, and so do the mentions unless the edit names some (then they replace
    /// them all). Pictures of new embeds must be attachments the message already has.
    ///
    /// # Errors
    /// A picture still to upload or a broken embed ([`Error::Protocol`]), embeds to a host
    /// that does not keep them ([`Error::Unsupported`]), or the host refused or did not
    /// answer.
    pub fn edit(&mut self, options: impl Into<EditMessage>) -> Result<()> {
        let o = options.into();
        let content = o.content.clone().unwrap_or_else(|| self.content.clone());
        let own: Vec<AttachmentId> = self.attachments.iter().map(|a| a.attachment_id).collect();
        // A message this client just posted does not list its attachments (only their ids
        // were at hand), so the host alone checks its pictures.
        let own = (!own.is_empty()).then_some(own.as_slice());
        let c = &self.channel.community;
        let edited = c
            .client
            .edit_with(c.id, self.channel.id, self.id, &content, &o, own)?;
        self.content = content;
        if let Some(embeds) = edited.embeds {
            self.embeds = embeds;
        }
        // As asked: the host may drop some (`Event::MessageUpdate` says which it kept).
        if let Some(mentions) = edited.mentions {
            self.mentions = mentions;
        }
        Ok(())
    }

    /// Deletes this message (one's own, or any with `MANAGE_MESSAGES`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn delete(&self) -> Result<()> {
        let c = &self.channel.community;
        c.client
            .delete_message(c.id, self.channel.id, self.id)
            .map(drop)
    }

    /// Adds `emoji` as this member.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn react(&self, emoji: &str) -> Result<()> {
        let c = &self.channel.community;
        c.client.react(c.id, self.channel.id, self.id, emoji)
    }

    /// Takes this member's `emoji` off.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn unreact(&self, emoji: &str) -> Result<()> {
        let c = &self.channel.community;
        c.client.unreact(c.id, self.channel.id, self.id, emoji)
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.content)
    }
}

/// A message known only by its id, as an edit, a deletion or a reaction names it: the client
/// keeps no message history, so its text and author are not at hand. It acts like a
/// [`Message`].
#[derive(Clone)]
pub struct PartialMessage {
    pub(crate) channel: Channel,
    pub(crate) id: MessageId,
}

impl fmt::Debug for PartialMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartialMessage")
            .field("id", &self.id)
            .field("channel", &self.channel.id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for PartialMessage {
    fn eq(&self, other: &Self) -> bool {
        (self.channel == other.channel) && self.id == other.id
    }
}

impl PartialMessage {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> MessageId {
        self.id
    }

    /// Its channel.
    #[must_use]
    pub const fn channel(&self) -> &Channel {
        &self.channel
    }

    /// Its community.
    #[must_use]
    pub const fn community(&self) -> &Community {
        &self.channel.community
    }

    /// Answers this message in its channel: text, or [`MessageOptions`].
    ///
    /// # Errors
    /// As [`Channel::send`].
    pub fn reply(&self, options: impl Into<MessageOptions>) -> Result<Message> {
        self.channel.send(options.into().reply_to(self.id))
    }

    /// Edits this message (one of this member's): new text, or an [`EditMessage`] with its
    /// text and new embeds (whose pictures must be attachments the message already has) or
    /// mentions.
    ///
    /// # Errors
    /// No text given ([`Error::Protocol`]: a partial message does not know its own, and the
    /// protocol replaces it), or as [`Message::edit`].
    pub fn edit(&self, options: impl Into<EditMessage>) -> Result<()> {
        let o = options.into();
        let Some(content) = &o.content else {
            return Err(Error::Protocol(
                "message.edit: a partial message's text is not known; give the text".into(),
            ));
        };
        let c = &self.channel.community;
        c.client
            .edit_with(c.id, self.channel.id, self.id, content, &o, None)
            .map(drop)
    }

    /// Deletes this message (one's own, or any with `MANAGE_MESSAGES`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn delete(&self) -> Result<()> {
        let c = &self.channel.community;
        c.client
            .delete_message(c.id, self.channel.id, self.id)
            .map(drop)
    }

    /// Adds `emoji` as this member.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn react(&self, emoji: &str) -> Result<()> {
        let c = &self.channel.community;
        c.client.react(c.id, self.channel.id, self.id, emoji)
    }

    /// Takes this member's `emoji` off.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn unreact(&self, emoji: &str) -> Result<()> {
        let c = &self.channel.community;
        c.client.unreact(c.id, self.channel.id, self.id, emoji)
    }
}

impl From<&Message> for PartialMessage {
    fn from(m: &Message) -> Self {
        Self {
            channel: m.channel.clone(),
            id: m.id,
        }
    }
}

impl Channel {
    /// The message `id` in this channel, to act on without fetching it.
    #[must_use]
    pub fn message(&self, id: MessageId) -> PartialMessage {
        PartialMessage {
            channel: self.clone(),
            id,
        }
    }
}

/// A file on a message.
#[derive(Clone)]
pub struct Attachment {
    message: Message,
    data: AttachmentData,
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Attachment")
            .field(&self.data.attachment_id)
            .finish()
    }
}

impl Attachment {
    /// Its id.
    #[must_use]
    pub const fn id(&self) -> AttachmentId {
        self.data.attachment_id
    }

    /// Its name (empty when the cache does not have it).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.data.name
    }

    /// Its size in bytes.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.data.size
    }

    /// Its media type.
    #[must_use]
    pub fn content_type(&self) -> &str {
        &self.data.mime
    }

    /// The attachment as the protocol describes it.
    #[must_use]
    pub const fn data(&self) -> &AttachmentData {
        &self.data
    }

    /// The message it is on.
    #[must_use]
    pub const fn message(&self) -> &Message {
        &self.message
    }

    /// Downloads the file into the folder `dest` under a safe name and answers its path,
    /// once its size and SHA3-256 match.
    ///
    /// # Errors
    /// The host refused, the transfer failed or timed out, or the file does not match.
    pub fn download(&self, dest: impl AsRef<Path>) -> Result<PathBuf> {
        let channel = &self.message.channel;
        let c = &channel.community;
        c.client.download(c.id, channel.id, &self.data, dest)
    }
}
