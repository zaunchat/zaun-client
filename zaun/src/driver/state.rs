//! The driver's state: one link per host connection, the join in progress, and the requests.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use zaun_community_protocol::client::member::InvitePayload;
use zaun_community_protocol::client::owner::{Genesis, HostInfo};
use zaun_community_protocol::client::{ClientError, Response, Session};
use zaun_community_protocol::command::object::Attachment;
use zaun_community_protocol::command::sync::SnapshotPart;
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::ids::{
    AttachmentId, Challenge, ChannelId, CommunityId, HostId, MemberId, RequestId,
};
use zaun_community_protocol::signed::{AcceptedState, ValidPair};

use crate::api::HandOff;
use crate::cache::CommunityData;
use crate::error::Result;
use crate::pins::{KeyHash, Seen};

/// Sends one command on a session; boxed so one request type carries every command body.
pub(crate) type SendFn =
    Box<dyn FnOnce(&mut Session, u64) -> std::result::Result<RequestId, ClientError> + Send>;

/// The caches, shared with the [`Client`](crate::Client) handle (read) and the driver (write).
pub(crate) type Shared = Arc<Mutex<BTreeMap<CommunityId, CommunityData>>>;

/// What the handle asks the driver to do.
#[cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "the WebAssembly build closes without Stop")
)]
pub(crate) enum Request {
    /// Ask `member` for a direct message (ADR-0025), connecting by `persona` once accepted.
    DmAsk {
        community: CommunityId,
        member: MemberId,
        note: Option<String>,
        persona: simplex_client::types::model::Persona,
        reply: Sender<Result<Response>>,
    },
    /// Accept a request made to this member, by `persona`.
    DmAccept {
        community: CommunityId,
        request: Box<zaun_community_protocol::command::dm_request::DmRequest>,
        persona: simplex_client::types::model::Persona,
        reply: Sender<Result<Response>>,
    },
    /// A one-time SimpleX link by `persona`, to share.
    ContactLink {
        persona: simplex_client::types::model::Persona,
        reply: Sender<Result<String>>,
    },
    /// Join a SimpleX link (one-time or an address) by `persona`.
    OpenContactLink {
        link: String,
        persona: simplex_client::types::model::Persona,
        reply: Sender<Result<()>>,
    },
    /// Accept a request through the user's SimpleX address by `persona`.
    ContactAccept {
        request: i64,
        persona: simplex_client::types::model::Persona,
        reply: Sender<Result<()>>,
    },
    /// Repair a community's connection now (`repair.rs`).
    Repair {
        community: CommunityId,
        reply: Sender<Result<()>>,
    },
    /// How a community's connection is doing.
    Details {
        community: CommunityId,
        reply: Sender<Option<crate::health::ConnectionDetails>>,
    },
    /// Join with an invitation.
    Join {
        link: Box<InvitePayload>,
        name: String,
        reply: Sender<Result<CommunityId>>,
    },
    /// Create a community on a host.
    Create {
        host: HostInfo,
        name: String,
        display_name: String,
        root: SecretKey,
        /// The recovery (next root) key the genesis commits to.
        recovery: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    /// Send a command in a community: `kind` (its name) and `channel` (its envelope's) say
    /// which rate limits it falls under before it is sent.
    Command {
        community: CommunityId,
        kind: &'static str,
        channel: Option<ChannelId>,
        send: SendFn,
        reply: Sender<Result<Response>>,
    },
    /// Send the staged file of attachment `id` (declared already) and answer once the host
    /// stored it (`attachment.updated`).
    Upload {
        community: CommunityId,
        id: AttachmentId,
        staged: PathBuf,
        progress: Option<UploadProgress>,
        reply: Sender<Result<AttachmentId>>,
    },
    /// Put the staged file on the file servers as relay upload `name`, release it here and
    /// answer its sender description (the staged copy is dropped either way); given up at
    /// `deadline_ms`.
    RelayUpload {
        name: String,
        staged: PathBuf,
        deadline_ms: u64,
        /// How it is cut into chunks (`files::chunk_plan`).
        plan: simplex_client::types::model::ChunkPlan,
        progress: Option<UploadProgress>,
        reply: Sender<Result<zaun_community_protocol::command::attachment::SenderFile>>,
    },
    /// Receive the big expression image `sha3` (§8.16) the host is about to send as a file;
    /// `reply` gets its bytes, checked against the hash. `size`: as the cache says, or `None`
    /// when it does not know (any size up to the largest image the protocol allows).
    ExpectImage {
        community: CommunityId,
        sha3: [u8; 32],
        size: Option<u64>,
        reply: Sender<Result<Vec<u8>>>,
    },
    /// Stop waiting for image `sha3` (the caller gave up).
    ForgetImage([u8; 32]),
    /// Stop waiting for relay upload `name` and take it off the servers (the caller gave up).
    ForgetRelay(String),
    /// Take a released upload the host refused back from its description and delete it.
    Reclaim(zaun_community_protocol::command::attachment::SenderFile),
    /// Receive the file of `attachment` the host is about to send, into `dest`.
    Expect {
        community: CommunityId,
        attachment: Box<Attachment>,
        dest: PathBuf,
        reply: Sender<Result<PathBuf>>,
    },
    /// [`Expect`](Self::Expect), read while it downloads: `reply` hears the host's chat
    /// (friend) and the file's message once the offer is accepted, and then any failure
    /// before the file's stream opens (WebAssembly only).
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(dead_code, reason = "only WebAssembly holds files in memory to stream")
    )]
    ExpectStream {
        community: CommunityId,
        attachment: Box<Attachment>,
        reply: Sender<Result<(i64, i64)>>,
    },
    /// Stop waiting for attachment `id` (its command was refused or timed out).
    Forget(AttachmentId),
    /// Follow `community` to the host the owner named, when no descriptor update arrived.
    Follow {
        community: CommunityId,
        host: HostInfo,
        reply: Sender<Result<HostId>>,
    },
    /// As the owner, hand `community` to `host` and publish that on the current host.
    HandOff {
        community: CommunityId,
        host: HostInfo,
        root: SecretKey,
        reply: Sender<Result<HandOff>>,
    },
    /// As the owner, rotate `community`'s root to `recovery` (the committed next key) and
    /// publish the rotated descriptor; answers the new revision.
    Recover {
        community: CommunityId,
        recovery: SecretKey,
        reply: Sender<Result<u64>>,
    },
    /// Pin `hash` as `member`'s key on first sight, saved before the answer, or compare it
    /// with the pin.
    Pin {
        community: CommunityId,
        member: MemberId,
        hash: KeyHash,
        reply: Sender<Result<Seen>>,
    },
    /// A post for the outbox, its outcome reported as an event (`Channel::send_pending`).
    Post {
        prepared: Box<zaun_community_protocol::client::Prepared>,
        post: PendingPost,
        created: u64,
    },
    /// Send failed post `pending` again, as a new post.
    RetryPost {
        pending: u64,
        reply: Sender<Result<()>>,
    },
    /// Drop failed post `pending`.
    DiscardPost {
        pending: u64,
        reply: Sender<Result<()>>,
    },
    /// Reports an event (the outcome of a post that uploaded files first).
    Emit(crate::event::Event),
    /// typing: tell the host this member is typing in `channel` (a signal, no answer).
    Typing {
        community: CommunityId,
        channel: ChannelId,
    },
    /// typing: tell the host this member stopped typing in `channel` (the draft emptied, the
    /// composer lost focus).
    StopTyping {
        community: CommunityId,
        channel: ChannelId,
    },
    /// typing: the channel this client views in `community` (`None`: none); the host
    /// forwards typing only to viewers.
    Viewing {
        community: CommunityId,
        channel: Option<ChannelId>,
    },
    /// presence: set this member's status and activity in every community.
    Presence {
        status: zaun_community_protocol::command::signal::PresenceStatus,
        activity: Option<zaun_community_protocol::command::object::Activity>,
    },
    /// Save and stop.
    Stop,
}

/// What a pending post's outcome event needs besides the host's answer.
pub(crate) struct PendingPost {
    pub(crate) pending: u64,
    pub(crate) channel: ChannelId,
    pub(crate) author: MemberId,
    pub(crate) content: String,
    pub(crate) embeds: Vec<zaun_community_protocol::command::object::Embed>,
    pub(crate) reply_to: Option<zaun_community_protocol::ids::MessageId>,
    /// As asked; the host may drop some.
    pub(crate) mentions: zaun_community_protocol::command::object::Mentions,
    /// Stickers (specification §8.16), as asked.
    pub(crate) stickers: Vec<zaun_community_protocol::ids::ExpressionId>,
}

/// An upload sent, waiting for the host's verdict.
pub(crate) struct UploadWait {
    pub(crate) friend: i64,
    pub(crate) staged: PathBuf,
    pub(crate) progress: Option<UploadProgress>,
    pub(crate) reply: Sender<Result<AttachmentId>>,
}

/// Where an upload's progress goes: bytes out and the total, in the units SimpleX counts
/// them (a relay upload's encrypted bytes, a sent file's own). Bounded by SimpleX's
/// throttle, about a hundred a file; the caller drains it while it waits.
pub(crate) type UploadProgress = Sender<(u64, u64)>;

/// A download asked for, waiting for the host's file.
pub(crate) struct DownloadWait {
    pub(crate) friend: i64,
    /// The community, for its progress events.
    pub(crate) community: CommunityId,
    /// The last progress reported, percent; only a change is reported again.
    pub(crate) percent: Option<u8>,
    pub(crate) attachment: Attachment,
    pub(crate) to: Delivery,
    /// The chat item, once the offer arrived and this client accepted it.
    pub(crate) item: Option<i64>,
}

/// Where an expected attachment goes.
pub(crate) enum Delivery {
    /// The whole file, checked, into `dest` (natively) or file memory.
    File {
        dest: PathBuf,
        reply: Sender<Result<PathBuf>>,
    },
    /// Read while it downloads: its message once accepted, then a failure, if any (unbounded,
    /// so the driver never blocks on it).
    Stream(Sender<Result<(i64, i64)>>),
}

/// Why a new connection is being made.
pub(crate) enum Purpose {
    Join {
        link: Box<InvitePayload>,
        name: String,
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    Create {
        host: HostInfo,
        name: String,
        display_name: String,
        root: SecretKey,
        recovery: Box<SecretKey>,
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    /// A saved community after a restart.
    Resume,
    /// The community's new host, after a move (`Driver::moves` holds the rest).
    Move(CommunityId),
}

/// A connection waiting for the host to accept it; one at a time.
pub(crate) struct Pending {
    pub(crate) purpose: Purpose,
    pub(crate) deadline_ms: u64,
    /// The address dialled, as passed to SimpleX: the welcome's delegation must list it.
    pub(crate) address: String,
}

/// Who is waiting for a response.
pub(crate) enum Waiter {
    User(Sender<Result<Response>>),
    Joined {
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
        resign: Option<Resign>,
    },
    Created {
        root: SecretKey,
        recovery: Box<SecretKey>,
        key: SecretKey,
        /// The genesis pair, verified, for the link once the host answers.
        pair: Option<Box<ValidPair>>,
        reply: Sender<Result<CommunityId>>,
        resign: Option<Resign>,
    },
    Snapshot(SnapshotPart),
    /// `command.list` or `bot.list`, after the snapshot.
    Apps(super::apps::AppsPart),
    /// presence: a `presence.list` page, asked for once the community is ready; `true` for
    /// the first, which replaces the presences the cache held.
    Presences(bool),
    /// `migration.reauth` at a community's new host.
    Reauth(CommunityId),
    /// `community.descriptor.publish` of a hand-off.
    HandOff {
        community: CommunityId,
        host: HostInfo,
        made: Box<HandOff>,
        reply: Sender<Result<HandOff>>,
    },
    /// `community.descriptor.publish` of a root rotation (recovery).
    Recover(Box<super::recover::Recovering>),
    /// A post of the outbox, by its `pending` number.
    Outbox(u64),
    /// Encrypted channels: the driver's own `e2ee.*` requests.
    E2ee(super::e2ee::E2eeWait),
}

/// What a join or a creation needs to sign its registration again, once, over a newer
/// challenge: a host before 0.2.1 answers a resent hello with a new one and refuses a
/// registration over the first (§4.4).
pub(crate) enum Resign {
    Join {
        link: Box<InvitePayload>,
        name: String,
        challenge: Challenge,
    },
    Create {
        genesis: Box<Genesis>,
        display_name: String,
        challenge: Challenge,
    },
}

/// One host connection, bound to one community once joined.
pub(crate) struct Link {
    pub(crate) friend: i64,
    pub(crate) community: Option<CommunityId>,
    pub(crate) session: Session,
    /// The host address this connection was dialled at, saved with the binding so a restart
    /// checks every welcome against it (`None`: not known, so a welcome is refused).
    pub(crate) address: Option<String>,
    /// Set until the first welcome on this connection.
    pub(crate) purpose: Option<Purpose>,
    /// Requests awaiting a response; each leaves on its response or when the session gives up.
    pub(crate) waiters: HashMap<RequestId, Waiter>,
    /// Snapshot parts still loading; `Ready` is reported when this reaches zero.
    pub(crate) loading: u8,
    /// Cursors changed since the last save.
    pub(crate) dirty: bool,
    pub(crate) deadline_ms: Option<u64>,
    /// The newest descriptor state accepted for this community (anti-rollback, §4.3).
    pub(crate) accepted: Option<AcceptedState>,
    /// The newest verified descriptor and delegation (the welcome's, or the genesis).
    pub(crate) pair: Option<Box<ValidPair>>,
    /// The descriptor hash and rotation count of the pair in `pair.json`, so an unchanged pair
    /// is not written again (a chain a welcome completed is).
    pub(crate) pair_saved: Option<([u8; 32], usize)>,
    /// The snapshot was asked for right behind `invite.redeem` (the host runs one connection's
    /// commands in order), so the binding does not ask again; cleared when one of those parts
    /// is answered before the binding, which then asks.
    pub(crate) early_snapshot: bool,
    /// Resumed, and welcomed without its binding: the member was removed while away, and the
    /// host says why next (`member.removed`). Nothing is loaded meanwhile.
    pub(crate) unbound: bool,
    /// Streams the host no longer keeps far enough back, restarted behind a snapshot.
    pub(crate) resync: super::resync::Resync,
    /// Channel events reported ahead of their cursor (tiered push), reported once.
    pub(crate) early: super::unread::Early,
    /// Since when the connection lacks post-quantum both ways: nothing is sent or taken on it
    /// meanwhile (`changed`).
    pub(crate) pq_off_since: Option<u64>,
    /// The welcome frame's expression limits, which the verified welcome leaves out.
    pub(crate) welcome_peek: super::welcome_peek::WelcomePeek,
    /// How the connection is doing, and its repairs (`repair.rs`).
    pub(crate) health: super::repair::Health,
}

impl Link {
    pub(crate) fn new(friend: i64, session: Session, purpose: Option<Purpose>) -> Self {
        Self {
            friend,
            community: None,
            session,
            address: None,
            purpose,
            waiters: HashMap::new(),
            loading: 0,
            dirty: false,
            deadline_ms: None,
            accepted: None,
            pair: None,
            pair_saved: None,
            early_snapshot: false,
            unbound: false,
            resync: super::resync::Resync::default(),
            early: super::unread::Early::default(),
            pq_off_since: None,
            welcome_peek: super::welcome_peek::WelcomePeek::default(),
            health: super::repair::Health::default(),
        }
    }

    /// The channel cursors as saved.
    pub(crate) fn channel_seqs(&self, channels: &[ChannelId]) -> Vec<(ChannelId, u64)> {
        channels
            .iter()
            .filter_map(|c| self.session.cursors().channel(c).map(|s| (*c, s)))
            .collect()
    }
}
