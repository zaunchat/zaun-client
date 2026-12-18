//! Starting a [`Client`]: the SimpleX store, its passphrase, relays and timeouts.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use crate::client::Client;
use crate::error::Result;
use crate::wire::DATA_TAG;

/// Configures a [`Client`]. The directory holds the SimpleX store and `zaun/`, the community
/// keys and state; give every client its own.
pub struct ClientBuilder {
    pub(crate) dir: PathBuf,
    pub(crate) simplex: simplex_client::ClientBuilder,
    pub(crate) timeout: Duration,
    pub(crate) join_timeout: Duration,
    pub(crate) transfer_timeout: Duration,
    /// Every relay given, to know which XFTP servers uploads go to.
    pub(crate) relays: Vec<String>,
    /// Never tell a host "no channel viewed" ([`ClientBuilder::all_channels`]).
    pub(crate) all_channels: bool,
}

impl ClientBuilder {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            simplex: simplex_client::Client::builder(dir.clone()).data_tag(DATA_TAG),
            dir,
            timeout: Duration::from_secs(60),
            join_timeout: Duration::from_secs(120),
            transfer_timeout: Duration::from_secs(600),
            relays: Vec::new(),
            all_channels: false,
        }
    }

    /// The SimpleX profile name a new store starts with.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.simplex = self.simplex.name(name);
        self
    }

    /// The store passphrase.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.simplex = self.simplex.key(key);
        self
    }

    /// Adds a relay: an SMP server (`smp://…`) or an XFTP file server (`xftp://…`). With no
    /// SMP server the official SimpleX servers are used, and with them the official file
    /// servers unless an `xftp://` one is given. Uploads go only to these file servers, so
    /// they must be among the ones a community's host downloads from
    /// ([`CommunityData::attachments`](crate::CommunityData::attachments)).
    #[must_use]
    pub fn relay(mut self, address: impl Into<String>) -> Self {
        let address = address.into();
        self.relays.push(address.clone());
        self.simplex = self.simplex.relay(address);
        self
    }

    /// Where the SimpleX client logs (stderr by default).
    #[must_use]
    pub fn log(mut self, sink: impl Write + Send + 'static) -> Self {
        self.simplex = self.simplex.log(sink);
        self
    }

    /// The relay connections' timings, for a slow or unreliable link: longer timeouts, more
    /// patience before a connection is given up, fewer keepalives (see
    /// [`RelayTimings`](crate::RelayTimings); each left out keeps its default).
    #[must_use]
    pub fn relay_timings(mut self, timings: simplex_client::RelayTimings) -> Self {
        self.simplex = self.simplex.relay_timings(timings);
        self
    }

    /// How long a command waits for the host's answer (60 s by default).
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// How long a join or a community creation may take, connection included (120 s).
    #[must_use]
    pub const fn join_timeout(mut self, timeout: Duration) -> Self {
        self.join_timeout = timeout;
        self
    }

    /// How long an attachment upload or download may take (10 minutes by default).
    #[must_use]
    pub const fn transfer_timeout(mut self, timeout: Duration) -> Self {
        self.transfer_timeout = timeout;
        self
    }

    /// Every channel's events in full, live, for a program that reads them all (a bot on a
    /// member account, a logger). By default a client tells each host after every
    /// connection which channel it views, `none` until [`Client::set_viewing`] names one, and
    /// the host then sends the other channels' events only as unread counts and mentions
    /// (specification §10.5, tiered push). With this, a community whose view was never set
    /// (or was cleared) says nothing, and its host keeps pushing everything. Costs the host
    /// and this client a message per event.
    #[must_use]
    pub const fn all_channels(mut self, all: bool) -> Self {
        self.all_channels = all;
        self
    }

    /// Starts the SimpleX client and reconnects every saved community.
    ///
    /// # Errors
    /// The SimpleX client failed to start (wrong passphrase, unreadable store).
    pub fn start(self) -> Result<Client> {
        Client::start(self)
    }
}
