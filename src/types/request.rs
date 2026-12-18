//! What you ask the client to do.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::types::kind::FileKind;
use crate::types::model::bytes;
use crate::types::model::{
    CallRequest, ChatPrefs, ChatProfile, ChatRef, GroupPrefs, LinkInfo, MemberRole, Persona,
    Picture, SenderDescription, StreamRequest,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "c", rename_all = "snake_case")]
pub enum Request {
    SetProfile(ChatProfile),
    SetPicture(Option<Picture>),
    SetGroupPicture {
        group: i64,
        picture: Option<Picture>,
    },
    CreateInvite,
    /// An invitation the user answers incognito: whoever joins it knows the user only by a
    /// random name (`APIAddContact` incognito).
    CreateIncognitoInvite,
    /// Connects through a link incognito (`APIConnect` incognito).
    ConnectIncognito(String),
    /// Accepts a request incognito (`APIAcceptContact` incognito).
    AcceptIncognito(i64),
    Connect(String),
    /// Connects through an invitation or an address with a new connection, even when one
    /// made through the same link exists (`Connect` reads that one back instead). For apps that
    /// keep one connection per purpose, such as one per Zaun community on a host.
    ConnectNew(String),
    /// [`ConnectNew`](Self::ConnectNew) incognito: every such connection gets a random name of
    /// its own, so whoever answers two of them cannot tell they are the same user. It fails
    /// rather than fall back to the user's profile. For apps that keep one unlinkable
    /// connection per purpose, such as one per Zaun community.
    ConnectNewIncognito(String),
    /// An invitation whoever joins knows the user by `persona` only: a name and picture for
    /// that one friend, as an incognito invitation's random name.
    CreateInviteAs(Persona),
    /// [`ConnectNew`](Self::ConnectNew) by `persona` only.
    ConnectNewAs {
        link: String,
        persona: Persona,
    },
    /// Accepts a request by `persona` only.
    AcceptAs {
        request: i64,
        persona: Persona,
    },
    Accept(i64),
    Reject(i64),
    CreateAddress,
    DeleteAddress,
    Send {
        chat: ChatRef,
        text: String,
        reply_to: Option<i64>,
        /// Members named with @: name as written, member number.
        mentions: Vec<(String, i64)>,
    },
    SendFile {
        chat: ChatRef,
        path: PathBuf,
        kind: FileKind,
        #[serde(with = "bytes::opt", default)]
        preview: Option<Vec<u8>>,
        duration: Option<u32>,
        text: String,
    },
    /// Puts a file from the data folder on the file servers once, under the caller's `name`
    /// (1 to 128 bytes), to send to many friends with `SendUploaded`. A usable upload of that
    /// name and file is kept and nothing goes up again; one that failed, expires within two
    /// hours or was another file is made again. Told as `Event::Upload`.
    UploadFile {
        name: String,
        path: PathBuf,
    },
    /// `UploadFile` with chunks cut by `plan`: `ChunkPlan::Streaming` for audio and video
    /// read while they download.
    UploadPlanned {
        name: String,
        path: PathBuf,
        plan: crate::types::model::ChunkPlan,
    },
    /// An ordinary file message to a friend from upload `name`, as `SendFile` sends one: the
    /// friend gets a recipient description of their own, and more recipients are added on
    /// the servers when the spare ones run out, so the file's bytes go up once. Sent before
    /// the upload is ready, it waits for it.
    SendUploaded {
        chat: ChatRef,
        name: String,
        kind: FileKind,
        #[serde(with = "bytes::opt", default)]
        preview: Option<Vec<u8>>,
        duration: Option<u32>,
        text: String,
    },
    /// Takes upload `name` off the file servers and forgets it; messages still waiting for it
    /// fail.
    DeleteUpload {
        name: String,
    },
    /// Takes over a file another client put on the servers, from its `sender` description,
    /// as upload `name`: `SendUploaded` then sends it as `file_name` of `size` bytes (the
    /// size before encryption) without any upload here, adding recipients as needed, and
    /// `DeleteUpload` takes it off the servers. Every server it names must be one of the
    /// client's own. It is usable until `expires` (epoch seconds) less two hours. An upload of
    /// that name with the same description is kept; another one is replaced (and deleted from
    /// the servers). Told as `Event::Upload` (`Ready`).
    AdoptUpload {
        name: String,
        sender: SenderDescription,
        file_name: String,
        size: u64,
        expires: Option<i64>,
    },
    /// Forgets upload `name` here without taking it off the servers. A ready upload is told
    /// as `Event::Upload` (`Released`) with its sender description, for another client to
    /// adopt; any other is forgotten silently.
    ReleaseUpload {
        name: String,
    },
    ReceiveFile {
        chat: ChatRef,
        item: i64,
    },
    /// `ReceiveFile`, read while it downloads instead of fetched whole: in a client that holds
    /// files in memory (WebAssembly), the file's stream opens once its description is here.
    /// Its result (`Received` or `Failed`) comes once every chunk went through the whole-file
    /// checks. Elsewhere the download fails at once.
    StreamFile {
        chat: ChatRef,
        item: i64,
    },
    CancelFile {
        chat: ChatRef,
        item: i64,
    },
    OpenFile {
        chat: ChatRef,
        item: i64,
    },
    LocateFile {
        chat: ChatRef,
        item: i64,
        tag: u64,
    },
    CreateGroupLink(i64),
    DeleteGroupLink(i64),
    Edit {
        chat: ChatRef,
        item: i64,
        text: String,
    },
    Delete {
        chat: ChatRef,
        item: i64,
    },
    React {
        chat: ChatRef,
        item: i64,
        emoji: String,
        on: bool,
    },
    SetMuted {
        chat: ChatRef,
        on: bool,
    },
    /// A message goes to another chat as the user's own, marked forwarded
    /// (`APIForwardChatItems`); a file goes again only when it is here.
    Forward {
        from: ChatRef,
        item: i64,
        to: ChatRef,
    },
    /// A live message: the friend or group sees it as it is written (`APISendMessages` live);
    /// `UpdateLive` sends the rest.
    SendLive {
        chat: ChatRef,
        text: String,
    },
    /// `request`, with what becomes of the messages it sends told against `tag` as
    /// `Event::SendStatus`: queued (with the item it made) or refused at once, then sent or
    /// failed per connection. A refusal is told there instead of as `Event::Failed`.
    Tagged {
        tag: u64,
        request: Box<Request>,
    },
    /// Application data for programs, not people: `x.msg.new` with the content type `tag`,
    /// which the official apps do not know and show as `fallback_text` (`MCUnknown`). No
    /// message is kept or shown here. A client that registered `tag` gets it as `Event::Data`.
    SendData {
        chat: ChatRef,
        tag: String,
        json: serde_json::Map<String, serde_json::Value>,
        fallback_text: String,
    },
    /// Several `SendData` to the contact `friend`, in order. Consecutive ones share a SimpleX
    /// message as a JSON batch (`[a,b]`, which every client splits on receipt) while the batch
    /// fits the message limit uncompressed: each SimpleX message costs a relay round trip on
    /// both sides, whatever its size. One that only fits compressed goes alone.
    SendDataBatch {
        friend: i64,
        tag: String,
        items: Vec<serde_json::Map<String, serde_json::Value>>,
        fallback_text: String,
    },
    /// The live message's text so far; `done` finishes it (`APIUpdateChatItem` live).
    /// `SendData` signed with the user's member key: in a channel, an owner's post as the
    /// channel that subscribers can verify (`sign=on`). Relays still read it.
    SendSignedData {
        chat: ChatRef,
        tag: String,
        json: serde_json::Map<String, serde_json::Value>,
        fallback_text: String,
    },
    UpdateLive {
        chat: ChatRef,
        item: i64,
        text: String,
        done: bool,
    },
    /// A text with a link, and the link's preview (`MCLink`); the page makes the preview.
    SendLink {
        chat: ChatRef,
        text: String,
        preview: LinkInfo,
        reply_to: Option<i64>,
    },
    /// Disappearing messages: new messages in the chat go `ttl` seconds after they are sent
    /// (the user's) or read (received ones); `None` turns it off. For a friend it is offered
    /// to them; for a group it is the group's preference, which only an owner sets.
    SetTimer {
        chat: ChatRef,
        ttl: Option<i64>,
    },
    /// Chat preferences: the user's own with `friend: None`, sent to every friend they change,
    /// or the user's overrides for one friend. A feature left out is not set at that level;
    /// disappearing messages keep their timer and their "allow" unless named.
    SetPrefs {
        friend: Option<i64>,
        prefs: ChatPrefs,
    },
    SetBlocked {
        friend: i64,
        on: bool,
    },
    SetMemberBlocked {
        group: i64,
        member: i64,
        on: bool,
    },
    /// An admin changes a member's role (`APIMembersRole`); an invited member who has not
    /// joined yet is sent the invitation again with it.
    SetMemberRole {
        group: i64,
        member: i64,
        role: MemberRole,
    },
    /// A moderator blocks a member's messages for everyone (`APIBlockMembersForAll`).
    BlockMemberForAll {
        group: i64,
        member: i64,
        on: bool,
    },
    /// An admin removes a member, and with `messages` marks what they wrote deleted for all
    /// (`APIRemoveMembers`).
    RemoveMember {
        group: i64,
        member: i64,
        messages: bool,
    },
    /// The group is deleted here; an owner deletes it for every member too (`APIDeleteChat`).
    DeleteGroup(i64),
    /// An owner changes the group's name and description (`APIUpdateGroupProfile`).
    SetGroupProfile {
        group: i64,
        name: String,
        description: Option<String>,
    },
    /// An owner changes the group's preferences (`APIUpdateGroupProfile`).
    SetGroupPrefs {
        group: i64,
        prefs: GroupPrefs,
    },
    /// Asks a group member to talk directly: a one-time link goes over the group connection,
    /// with `text` if given (`APICreateMemberContact`, `APISendMemberContactInvitation`). The
    /// member shows as a friend, connecting, until they accept.
    ContactMember {
        group: i64,
        member: i64,
        text: Option<String>,
    },
    /// "Fix connection": a new ratchet with a friend, or with `member` of a group
    /// (`APISyncContactRatchet`, `APISyncGroupMemberRatchet`). Without `force` only a
    /// connection that needs one is fixed; the engine starts that one itself anyway.
    SyncRatchet {
        chat: ChatRef,
        member: Option<i64>,
        force: bool,
    },
    /// The address's settings: accept requests as they come, and send `auto_reply` to each
    /// friend made through it once connected (`APISetAddressSettings`).
    SetAddressSettings {
        auto_accept: bool,
        auto_reply: Option<String>,
    },
    /// Shows the address in the profile every friend gets, or takes it out
    /// (`APISetProfileAddress`).
    ShareAddress(bool),
    /// A moderator deletes a member's message for everyone (`APIDeleteMemberChatItem`).
    Moderate {
        group: i64,
        item: i64,
    },
    /// Deletes a message here only, with its file (`APIDeleteChatItem` `CIDMInternal`).
    DeleteForMe {
        chat: ChatRef,
        item: i64,
    },
    /// Deletes every message of a conversation here, with their files (`APIClearChat`).
    ClearChat(ChatRef),
    /// The conversation is read up to and including `item` (`APIChatItemsRead`).
    MarkReadUpTo {
        chat: ChatRef,
        item: i64,
    },
    /// Marks a conversation unread, or takes the mark off (`APIChatUnread`).
    SetUnreadMark {
        chat: ChatRef,
        on: bool,
    },
    /// The user's own name for a friend or a group, never sent (`APISetContactAlias`,
    /// `APISetGroupAlias`); empty takes it off.
    SetAlias {
        chat: ChatRef,
        alias: String,
    },
    /// Messages older than `ttl` seconds are deleted here (`APISetChatItemTTL`,
    /// `APISetChatTTL`). `chat: None` sets the user's own, `None` or 0 keeping them; for one
    /// chat `None` follows the user's own and `Some(0)` keeps them.
    SetMessageTtl {
        chat: Option<ChatRef>,
        ttl: Option<i64>,
    },
    ShowCode(i64),
    Verify {
        friend: i64,
        code: String,
    },
    Members(i64),
    MarkRead(ChatRef),
    History {
        chat: ChatRef,
        before: Option<i64>,
        count: u32,
        tag: u64,
    },
    Refresh,
    /// The network changed (another interface, back from sleep): every relay connection is
    /// dropped and dialled again now, without waiting out its back-off
    /// (`reconnectAllServers`).
    Reconnect,
    NewGroup(String),
    /// A channel with this name on the chat relays `SetChatRelays` gave (`APINewPublicGroup`).
    NewChannel(String),
    /// Tests a chat relay's address (`APITestChatRelay`): its link is read and joined with a
    /// challenge the relay must sign with the address's key; answered by `Event::RelayTest`.
    TestChatRelay(String),
    /// Invites more of the caller's chat relays to a channel the user owns (`APIAddGroupRelays`).
    AddChannelRelays {
        group: i64,
        relays: Vec<super::model::ChatRelay>,
    },
    /// The chat relays new channels are made on; only these are ever used.
    SetChatRelays(Vec<super::model::ChatRelay>),
    AddMember {
        group: i64,
        friend: i64,
    },
    JoinGroup(i64),
    LeaveGroup(i64),
    RemoveFriend(i64),
    Call(CallRequest),
    Stream(StreamRequest),
}
