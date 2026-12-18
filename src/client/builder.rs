//! How a client starts: its folder, name, key, relays, log and timeout.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use crossbeam_channel::Receiver;
use zeroize::Zeroizing;

use super::error::{Error, Result};
use super::handle::Client;
use super::spawn::STORE_FILE;
use crate::engine::NativeAgent;
use crate::engine::agent_port::AgentPort;
use crate::engine::clock::{Clock, SystemClock};
use crate::engine::log::Log;
use crate::limits::is_valid_name;
use crate::smp::RelayTimings;
use crate::store::StoreError;
use crate::types::{Config, ErrorCode, ProxyFallback, ProxyMode, RequestKind};

/// Events kept for `events()` before the oldest are dropped.
pub(super) const EVENTS_CAP: usize = 1024;

/// Made by [`Client::builder`]; [`start`](Self::start) opens the store and connects.
#[must_use]
pub struct ClientBuilder {
    pub(super) config: Config,
    pub(super) log: Option<Log>,
    pub(super) timeout: Duration,
    pub(super) events_cap: usize,
    pub(super) relay_timings: RelayTimings,
}

impl ClientBuilder {
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            config: Config {
                dir,
                key: Zeroizing::new(String::new()),
                name: "SimpleX bot".into(),
                relays: Vec::new(),
                proxy_mode: ProxyMode::default(),
                proxy_fallback: ProxyFallback::default(),
                data_tags: std::collections::BTreeSet::new(),
                roster_deltas: false,
                keep_received_texts: true,
                received_texts_per_contact: None,
            },
            log: None,
            timeout: Duration::from_secs(60),
            events_cap: EVENTS_CAP,
            relay_timings: RelayTimings::default(),
        }
    }

    /// The display name a new store starts with; an existing store keeps its own.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.config.name = name.into();
        self
    }

    /// The passphrase that seals the store; required, and stretched with Argon2id. An owned
    /// `String` is taken as it is and wiped once the store is open; a `&str` stays the
    /// caller's to wipe ([`key_zeroizing`](Self::key_zeroizing) keeps it in one buffer).
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.config.key = Zeroizing::new(key.into());
        self
    }

    /// [`key`](Self::key) from a buffer that wipes itself: the client keeps no other copy,
    /// and wipes this one once the store is open, or when the start fails.
    pub fn key_zeroizing(mut self, key: Zeroizing<String>) -> Self {
        self.config.key = key;
        self
    }

    /// Adds a relay (`smp://…` or `xftp://…`). With none, the protocol's preset relays are used.
    pub fn relay(mut self, address: impl Into<String>) -> Self {
        self.config.relays.push(address.into());
        self
    }

    /// When messages go through one of our relays instead of straight to the recipient's,
    /// which would see our IP address ([`ProxyMode::Unknown`] by default: for relays not ours).
    pub fn private_routing(mut self, mode: ProxyMode) -> Self {
        self.config.proxy_mode = mode;
        self
    }

    /// Whether a message may go straight to the recipient's relay when private routing to it
    /// fails (no by default).
    pub fn allow_direct(mut self, allow: bool) -> Self {
        self.config.proxy_fallback = if allow {
            ProxyFallback::Allow
        } else {
            ProxyFallback::AllowProtected
        };
        self
    }

    /// Messages of content type `tag` arrive as [`Event::Data`](super::Event::Data) instead
    /// of a message (`Request::SendData` sends them).
    pub fn data_tag(mut self, tag: impl Into<String>) -> Self {
        self.config.data_tags.insert(tag.into());
        self
    }

    /// Hear what changed instead of whole chat lists: `FriendUpdate` and `GroupUpdate` join
    /// the adds and removes, and `Raw(Chats)` comes only after [`Client::refresh`] asks for
    /// it. The engine then sends only the friends and groups that changed
    /// (`Event::ChatsChanged`), not the whole list, so a large roster costs no more to keep
    /// than the changes. `friends()` and `groups()` stay current either way. Off by default.
    pub fn roster_deltas(mut self, on: bool) -> Self {
        self.config.roster_deltas = on;
        self
    }

    /// Whether what friends send in direct chats, other than files, is stored (yes by
    /// default). With `false` a received text, notice or call line still arrives as
    /// [`Event::Message`](super::Event::Message), but is never written to the store, so it is
    /// not in `history`, cannot be replied to, reacted to or forwarded by id, and its edits
    /// and deletions are ignored; a message the relay delivers again (after a crash before its
    /// acknowledgement) arrives again. Those stored before are deleted at [`start`](Self::start).
    /// File offers are always stored, as their downloads need them.
    pub fn keep_received_texts(mut self, keep: bool) -> Self {
        self.config.keep_received_texts = keep;
        self
    }

    /// While [`keep_received_texts`](Self::keep_received_texts) is on, at most `max` of each
    /// friend's received non-file items stay stored (all by default). Eviction: when one more
    /// is stored, the oldest past the newest `max` are deleted, and [`start`](Self::start)
    /// trims every friend's chat the same way; the caller is not told. Files and the user's
    /// own messages are never counted or deleted. `0` stores none.
    pub fn received_texts_per_contact(mut self, max: u32) -> Self {
        self.config.received_texts_per_contact = Some(max);
        self
    }

    /// Where the engine logs, one line per entry (standard error by default).
    pub fn log(mut self, sink: impl Write + Send + 'static) -> Self {
        self.log = Some(Log::new(sink));
        self
    }

    /// How long a method that waits for an answer waits (60 seconds by default).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The relay connections' timings, for a slow or unreliable link (each left out keeps
    /// its default: see [`RelayTimings`]).
    pub fn relay_timings(mut self, timings: RelayTimings) -> Self {
        self.relay_timings = timings;
        self
    }

    /// Opens the store, starts the engine and waits until it is ready.
    pub fn start(self) -> Result<Client> {
        let timings = self.relay_timings;
        self.start_with(Box::new(SystemClock), move |config, log| {
            NativeAgent::new_timed(&config.relays, log.clone(), timings)
        })
    }

    /// `agent` makes the agent on the engine thread, with the channel its network sends on.
    pub(crate) fn start_with<A, F>(self, clock: Box<dyn Clock>, agent: F) -> Result<Client>
    where
        A: AgentPort + 'static,
        F: FnOnce(&Config, &Log) -> (A, Receiver<A::Smp>) + Send + 'static,
    {
        if self.config.key.is_empty() {
            return Err(
                StoreError::Invalid("no store key: set one with ClientBuilder::key").into(),
            );
        }
        // Only a new store's user takes this name (Commands.hs `CreateActiveUser`:
        // `checkValidName`); an existing store keeps its own.
        let new_store = !self.config.dir.join(STORE_FILE).exists();
        if new_store && !is_valid_name(self.config.name.trim()) {
            return Err(Error::Failed {
                request: RequestKind::Start,
                code: ErrorCode::InvalidName,
                detail: format!("not a valid name: {:?}", self.config.name),
            });
        }
        Client::start(self, clock, agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_settings_reach_the_config_and_default_to_the_chats() {
        let b = ClientBuilder::new(PathBuf::from("x"));
        assert_eq!(b.config.proxy_mode, ProxyMode::Unknown);
        assert_eq!(b.config.proxy_fallback, ProxyFallback::AllowProtected);
        let b = b.private_routing(ProxyMode::Always).allow_direct(true);
        assert_eq!(b.config.proxy_mode, ProxyMode::Always);
        assert_eq!(b.config.proxy_fallback, ProxyFallback::Allow);
    }

    #[test]
    fn start_without_a_key_fails_before_touching_the_folder() {
        let dir = std::env::temp_dir().join("sxc-builder-no-key-never-made");
        let started = ClientBuilder::new(dir.clone()).start();
        assert!(matches!(started, Err(Error::Store(StoreError::Invalid(_)))));
        assert!(!dir.exists());
    }
}
