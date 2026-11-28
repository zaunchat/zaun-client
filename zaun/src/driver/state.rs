//! The driver's state: one link per host connection, the join in progress, and the requests.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use crossbeam_channel::Sender;
use zaun_community_protocol::client::member::InvitePayload;
use zaun_community_protocol::client::owner::HostInfo;
use zaun_community_protocol::client::{ClientError, Response, Session};
use zaun_community_protocol::command::sync::SnapshotPart;
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::ids::{ChannelId, CommunityId, RequestId};

use crate::cache::Community;
use crate::error::Result;

/// Sends one command on a session; boxed so one request type carries every command body.
pub(crate) type SendFn =
    Box<dyn FnOnce(&mut Session, u64) -> std::result::Result<RequestId, ClientError> + Send>;

/// The caches, shared with the [`Client`](crate::Client) handle (read) and the driver (write).
pub(crate) type Shared = Arc<Mutex<BTreeMap<CommunityId, Community>>>;

/// What the handle asks the driver to do.
pub(crate) enum Request {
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
        reply: Sender<Result<CommunityId>>,
    },
    /// Send a command in a community.
    Command {
        community: CommunityId,
        send: SendFn,
        reply: Sender<Result<Response>>,
    },
    /// Save and stop.
    Stop,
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
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    /// A saved community after a restart.
    Resume,
}

/// A connection waiting for the host to accept it; one at a time.
pub(crate) struct Pending {
    pub(crate) purpose: Purpose,
    pub(crate) deadline_ms: u64,
}

/// Who is waiting for a response.
pub(crate) enum Waiter {
    User(Sender<Result<Response>>),
    Joined {
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    Created {
        root: SecretKey,
        key: SecretKey,
        reply: Sender<Result<CommunityId>>,
    },
    Snapshot(SnapshotPart),
}

/// One host connection, bound to one community once joined.
pub(crate) struct Link {
    pub(crate) friend: i64,
    pub(crate) community: Option<CommunityId>,
    pub(crate) session: Session,
    /// Set until the first welcome on this connection.
    pub(crate) purpose: Option<Purpose>,
    /// Requests awaiting a response; each leaves on its response or when the session gives up.
    pub(crate) waiters: HashMap<RequestId, Waiter>,
    /// Snapshot parts still loading; `Ready` is reported when this reaches zero.
    pub(crate) loading: u8,
    /// Cursors changed since the last save.
    pub(crate) dirty: bool,
    pub(crate) deadline_ms: Option<u64>,
}

impl Link {
    pub(crate) fn new(friend: i64, session: Session, purpose: Option<Purpose>) -> Self {
        Self {
            friend,
            community: None,
            session,
            purpose,
            waiters: HashMap::new(),
            loading: 0,
            dirty: false,
            deadline_ms: None,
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
