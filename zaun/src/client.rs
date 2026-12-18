//! The [`Client`] handle: typed community commands, the cache and the event stream.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};
use simplex_client::engine::{Clock, SystemClock};
use zaun_community_protocol::client::member::InvitePayload;
use zaun_community_protocol::client::owner::{HostInfo, generate_recovery_key, generate_root_key};
use zaun_community_protocol::client::{Response, Session};
use zaun_community_protocol::command::Body;
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};
use zaun_community_protocol::keys::PublicKey;

use crate::builder::ClientBuilder;
use crate::cache::CommunityData;
use crate::driver::{self, Request, Shared};
use crate::error::{Error, Result};
use crate::events::Event;
use crate::objects::Community;
use crate::store::Store;

/// Events kept for an application that reads slowly; past this, new events are dropped (the
/// cache still applies them).
const EVENT_QUEUE: usize = 4096;

/// A Zaun client. Clones share one SimpleX client and one driver; methods may be called from
/// any thread, and block until the host answers or the timeout passes.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    requests: Sender<Request>,
    events: Receiver<crate::event::Event>,
    cache: Shared,
    /// Pinned member key hashes, written by the driver.
    pins: crate::pins::Book,
    simplex: simplex_client::Client,
    driver: Mutex<Option<JoinHandle<()>>>,
    timeout: Duration,
    join_timeout: Duration,
    pub(crate) dir: PathBuf,
    pub(crate) transfer_timeout: Duration,
    /// The XFTP servers this client's uploads go to.
    pub(crate) upload_servers: Vec<simplex_client::xftp::XftpServer>,
    /// Each community's voice session, which the driver hands the host's voice events.
    voice: crate::voice::Routes,
    /// Custom emoji and sticker images by hash, bounded ([`crate::expressions::ImageCache`]).
    images: Mutex<crate::expressions::ImageCache>,
    /// Sync traffic counts, written by the driver.
    stats: crate::sync_stats::Shared,
    /// The outbox as the driver last published it.
    outbox: driver::OutboxView,
    /// The rate limit holds as the driver last published them.
    rate: driver::RateView,
    /// Encrypted channels: the MLS state the driver keeps, to seal edits and read history.
    pub(crate) e2ee: crate::e2ee::Shared,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let _ = self.requests.send(Request::Stop);
        if let Some(h) = self
            .driver
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = h.join();
        }
        self.simplex.close();
    }
}

pub(crate) use crate::error::refused;

impl Client {
    /// A client whose SimpleX store and community state live in `dir`.
    pub fn builder(dir: impl AsRef<Path>) -> ClientBuilder {
        ClientBuilder::new(dir.as_ref().to_owned())
    }

    pub(crate) fn start(b: ClientBuilder) -> Result<Self> {
        let simplex = b.simplex.start()?;
        let (requests, rx) = crossbeam_channel::unbounded();
        let (out, events) = bounded(EVENT_QUEUE);
        let cache: Shared = Arc::default();
        let pins = crate::pins::Book::default();
        let voice = crate::voice::Routes::default();
        let stats = crate::sync_stats::Shared::default();
        let outbox = driver::OutboxView::default();
        let rate = driver::RateView::default();
        let e2ee = crate::e2ee::Shared::default();
        let (restored, wait_restored) = bounded(1);
        let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let handle = driver::spawn(
            simplex.clone(),
            Store::new(&b.dir),
            driver::Shares {
                cache: Arc::clone(&cache),
                pins: Arc::clone(&pins),
                voice: Arc::clone(&voice),
                stats: Arc::clone(&stats),
                outbox: Arc::clone(&outbox),
                rate: Arc::clone(&rate),
                e2ee: e2ee.clone(),
            },
            out,
            (rx, restored),
            millis(b.join_timeout),
            b.all_channels,
        )
        .map_err(|e| Error::Store(format!("thread: {e}")))?;
        // Saved communities, their caches and outboxes are back before the first call.
        let _ = wait_restored.recv();
        Ok(Self {
            inner: Arc::new(Inner {
                requests,
                events,
                cache,
                pins,
                simplex,
                driver: Mutex::new(Some(handle)),
                timeout: b.timeout,
                join_timeout: b.join_timeout,
                dir: b.dir.clone(),
                transfer_timeout: b.transfer_timeout,
                upload_servers: crate::files::upload_servers(&b.relays),
                voice,
                images: Mutex::default(),
                stats,
                outbox,
                rate,
                e2ee,
            }),
        })
    }

    /// The posts on their way and those that failed (`Channel::send_pending`), oldest first.
    #[must_use]
    pub fn outbox(&self) -> Vec<crate::OutboxEntry> {
        self.inner
            .outbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The rate limit holds in force now, of `community` or of every community: what the
    /// host refused for now, slowmode, and this client's own pacing under the host's budgets.
    /// User actions they hold wait in the client and go, in order, once each passes
    /// ([`Event::RateLimited`](crate::Event::RateLimited) and `RateLimitCleared` say when).
    #[must_use]
    pub fn rate_limits(&self, community: Option<CommunityId>) -> Vec<crate::RateHold> {
        let holds = self
            .inner
            .rate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        holds
            .iter()
            .filter(|h| community.is_none_or(|c| h.community == c))
            .cloned()
            .collect()
    }

    /// Sends failed post `pending` again, as a new post.
    ///
    /// # Errors
    /// No such failed post, or the client stopped.
    pub fn retry_post(&self, pending: u64) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.tell(Request::RetryPost { pending, reply })?;
        rx.recv().map_err(|_| Error::Closed)?
    }

    /// Drops failed post `pending` from the outbox.
    ///
    /// # Errors
    /// No such failed post, or the client stopped.
    pub fn discard_post(&self, pending: u64) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.tell(Request::DiscardPost { pending, reply })?;
        rx.recv().map_err(|_| Error::Closed)?
    }

    /// Tells the client the network changed (another interface, waking from sleep, back
    /// online): every relay connection is dialled again now instead of after its back-off,
    /// which grows to three minutes. Call it from the platform's connectivity callback.
    ///
    /// # Errors
    /// The SimpleX client stopped.
    pub fn network_changed(&self) -> Result<()> {
        self.inner.simplex.reconnect().map_err(Error::Simplex)
    }

    /// Repairs `community`'s connection now: a new ratchet with its host (SimpleX's "fix
    /// connection", forced), then a new hello. The driver repairs by itself too, after
    /// [`WELCOME_WAIT_MS`](crate::WELCOME_WAIT_MS) without a welcome; this is the button.
    /// [`Event::ConnectionRepairing`](crate::Event) follows, and `ConnectionRepaired` once
    /// the welcome verifies.
    ///
    /// # Errors
    /// [`Error::UnknownCommunity`], or the client stopped.
    pub fn repair_connection(&self, community: CommunityId) -> Result<()> {
        let (reply, rx) = bounded(1);
        self.tell(Request::Repair { community, reply })?;
        rx.recv().map_err(|_| Error::Closed)?
    }

    /// How `community`'s connection is doing: for a "connection details" view and for logs.
    /// `None` when this client has no connection for it.
    ///
    /// # Errors
    /// The client stopped.
    pub fn connection_details(
        &self,
        community: CommunityId,
    ) -> Result<Option<crate::ConnectionDetails>> {
        let (reply, rx) = bounded(1);
        self.tell(Request::Details { community, reply })?;
        rx.recv().map_err(|_| Error::Closed)
    }

    /// What this client sent and received on its community connections so far.
    #[must_use]
    pub fn sync_stats(&self) -> crate::SyncStats {
        self.inner.stats.snapshot()
    }

    /// The events, blocking for the next one; ends when the client stops.
    pub fn events(&self) -> impl Iterator<Item = Event> + Send + 'static {
        // Weak: an application that drops its last Client stops the driver, which ends this.
        let client = Arc::downgrade(&self.inner);
        self.inner
            .events
            .clone()
            .into_iter()
            .map_while(move |e| client.upgrade().map(|inner| Self { inner }.wrap(e)))
    }

    /// The next event, or `None` when none arrives within `timeout` or the client stopped.
    #[must_use]
    pub fn next_event(&self, timeout: Duration) -> Option<Event> {
        let e = self.inner.events.recv_timeout(timeout).ok()?;
        Some(self.wrap(e))
    }

    /// The SimpleX client underneath, for what Zaun does not wrap.
    #[must_use]
    pub fn simplex(&self) -> &simplex_client::Client {
        &self.inner.simplex
    }

    /// Milliseconds since the epoch, from the same clock the sessions use.
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        u64::try_from(SystemClock.wall_ms()).unwrap_or(0)
    }

    /// The communities this client belongs to.
    #[must_use]
    pub fn communities(&self) -> Vec<Community> {
        let ids: Vec<CommunityId> = self.lock().keys().copied().collect();
        ids.into_iter().map(|id| self.community(id)).collect()
    }

    /// The community `id`, as an object that acts for itself.
    #[must_use]
    pub fn community(&self, id: CommunityId) -> Community {
        Community {
            client: self.clone(),
            id,
        }
    }

    /// A copy of a community's cache.
    pub(crate) fn data(&self, id: &CommunityId) -> Option<CommunityData> {
        self.lock().get(id).cloned()
    }

    /// `f` over a community's cache, under the lock and without copying it: what the object
    /// handles read. `f` must not lock the cache again.
    pub(crate) fn read<T>(
        &self,
        id: &CommunityId,
        f: impl FnOnce(&CommunityData) -> T,
    ) -> Option<T> {
        self.lock().get(id).map(f)
    }

    /// Waits until `community`'s cache has loaded (its first [`Event::Ready`]), at most the
    /// join timeout; the community is joined either way.
    fn loaded(&self, id: CommunityId) -> Community {
        let deadline =
            self.now_ms() + u64::try_from(self.inner.join_timeout.as_millis()).unwrap_or(0);
        while self.now_ms() < deadline && self.read(&id, |c| c.loaded) != Some(true) {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.community(id)
    }

    /// What `community`'s host said it takes as attachments.
    pub(crate) fn host_attachments(
        &self,
        community: &CommunityId,
    ) -> Option<zaun_community_protocol::command::session::HostAttachments> {
        self.lock()
            .get(community)
            .and_then(|c| c.attachments.clone())
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<CommunityId, CommunityData>> {
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// DM: the cache itself, for [`crate::dm::settle`].
    pub(crate) fn shared_cache(&self) -> &Shared {
        &self.inner.cache
    }

    pub(crate) fn with_cache<T>(
        &self,
        f: impl FnOnce(&mut std::collections::BTreeMap<CommunityId, CommunityData>) -> T,
    ) -> T {
        f(&mut self.lock())
    }

    pub(crate) fn ask<T>(
        &self,
        make: impl FnOnce(Sender<Result<T>>) -> Request,
        wait: Duration,
        what: &'static str,
    ) -> Result<T> {
        let (tx, rx) = bounded(1);
        self.inner
            .requests
            .send(make(tx))
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(wait).map_err(|e| match e {
            crossbeam_channel::RecvTimeoutError::Timeout => Error::Timeout(what),
            crossbeam_channel::RecvTimeoutError::Disconnected => Error::Closed,
        })?
    }

    /// The command timeout this client was built with.
    pub(crate) fn inner_timeout(&self) -> Duration {
        self.inner.timeout
    }

    /// Hands the driver `request` with no answer awaited.
    pub(crate) fn tell(&self, request: Request) -> Result<()> {
        self.inner.requests.send(request).map_err(|_| Error::Closed)
    }

    /// Encrypted channels: the MLS state the driver keeps.
    pub(crate) fn e2ee_share(&self) -> &crate::e2ee::Shared {
        &self.inner.e2ee
    }

    pub(crate) fn inner_dir(&self) -> PathBuf {
        self.inner.dir.clone()
    }

    /// The image cache.
    pub(crate) fn image_cache(&self) -> std::sync::MutexGuard<'_, crate::expressions::ImageCache> {
        self.inner
            .images
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn command_timeout(&self) -> Duration {
        self.inner.timeout
    }

    pub(crate) fn join_timeout(&self) -> Duration {
        self.inner.join_timeout
    }

    pub(crate) fn transfer_timeout(&self) -> Duration {
        self.inner.transfer_timeout
    }

    pub(crate) fn upload_servers(&self) -> &[simplex_client::xftp::XftpServer] {
        &self.inner.upload_servers
    }

    /// A member's pinned key hash in `community`.
    pub(crate) fn pinned(
        &self,
        community: &CommunityId,
        member: &MemberId,
    ) -> Option<crate::pins::KeyHash> {
        self.inner
            .pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(community)?
            .get(member)
            .copied()
    }

    pub(crate) fn voice_routes(&self) -> crate::voice::Routes {
        Arc::clone(&self.inner.voice)
    }

    pub(crate) fn send_request(&self, request: Request) {
        let _ = self.inner.requests.send(request);
    }

    /// Joins a community with an invitation link (`zaun://join/…`) under `display_name`, and
    /// returns it once the host admitted this member and its cache loaded ([`Event::Ready`]
    /// still comes). A member pending approval is admitted later, by a moderator.
    ///
    /// # Errors
    /// [`Error::BadLink`], a refusal (expired, used up, banned), or a timeout.
    pub fn join(&self, link: &str, display_name: &str) -> Result<Community> {
        let link = InvitePayload::parse(link.trim()).map_err(|_| Error::BadLink)?;
        let name = display_name.to_owned();
        let id = self.ask(
            |reply| Request::Join {
                link: Box::new(link),
                name,
                reply,
            },
            self.inner.join_timeout,
            "the join",
        )?;
        Ok(self.loaded(id))
    }

    /// Creates a community named `name` on the host at `host_address` whose public key is
    /// `host_key` (what `zaun-host id` prints), as its owner `display_name`. The host must
    /// allow the creation.
    ///
    /// Two keys are made here and kept in `<dir>/zaun/<community>/` (mode 0600): the root key
    /// (`root.key`), the community's identity, and the recovery key (`recovery.key`), the next
    /// root key the community id commits to. The recovery key is the only way to replace a
    /// lost or stolen root key ([`Community::recover_root`]), so ask the user to export it
    /// ([`Community::export_recovery_key`]), keep it apart from this device, and then
    /// [`forget`](Community::forget_recovery_key) it here.
    ///
    /// # Errors
    /// The host refused (creation closed) or did not answer.
    pub fn create_community(
        &self,
        host_address: &str,
        host_key: PublicKey,
        name: &str,
        display_name: &str,
    ) -> Result<Community> {
        let no_rng = |_| Error::Protocol("no randomness".into());
        let root = generate_root_key().map_err(no_rng)?;
        let recovery = generate_recovery_key().map_err(no_rng)?;
        self.create_community_with_keys(host_address, host_key, name, display_name, root, recovery)
    }

    /// [`create_community`](Self::create_community) with the root and recovery keys made
    /// beforehand, so the community id can be allow-listed on the host first:
    /// `protocol::crypto::community_id(&root.public_key(),
    /// &protocol::crypto::next_root_hash(&recovery.public_key()))`.
    ///
    /// # Errors
    /// As [`create_community`](Self::create_community).
    pub fn create_community_with_keys(
        &self,
        host_address: &str,
        host_key: PublicKey,
        name: &str,
        display_name: &str,
        root: SecretKey,
        recovery: SecretKey,
    ) -> Result<Community> {
        let host = HostInfo::new(host_key, vec![host_address.to_owned()]);
        let (name, display_name) = (name.to_owned(), display_name.to_owned());
        let id = self.ask(
            |reply| Request::Create {
                host,
                name,
                display_name,
                root,
                recovery,
                reply,
            },
            self.inner.join_timeout,
            "the community creation",
        )?;
        Ok(self.loaded(id))
    }

    /// Sends any command and decodes its answer: the escape hatch for every command without a
    /// typed method. `channel` is the envelope's channel, for channel commands.
    ///
    /// # Errors
    /// [`Error::Refused`] with the host's error, [`Error::UnknownCommunity`], or a timeout.
    pub fn command<B>(
        &self,
        community: CommunityId,
        channel: Option<ChannelId>,
        body: B,
    ) -> Result<B::Response>
    where
        B: Body + Send + 'static,
        B::Response: serde::de::DeserializeOwned,
    {
        let send: driver::SendFn =
            Box::new(move |s: &mut Session, now| s.send(&body, Some(community), channel, now));
        let r: Response = self.ask(
            |reply| Request::Command {
                community,
                kind: B::NAME,
                channel,
                send,
                reply,
            },
            self.inner.timeout,
            B::NAME,
        )?;
        r.decode::<B>().map_err(|e| refused(B::NAME, e))
    }

    /// Sends the command called `name` (`"channel.update"`, …) with its body as JSON (the
    /// specification's field names) and answers the response body as JSON: [`command`]
    /// for a program that picks commands at run time. The body is checked as that command's
    /// type before it is sent. `session.hello` and signals are not sent this way.
    ///
    /// [`command`]: Self::command
    ///
    /// # Errors
    /// [`Error::Protocol`] for an unknown name or a body that does not fit it; then as
    /// [`command`](Self::command).
    pub fn command_named(
        &self,
        community: CommunityId,
        channel: Option<ChannelId>,
        name: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let (send, kind) =
            crate::named::named(name, body, community, channel).map_err(Error::Protocol)?;
        let r: Response = self.ask(
            |reply| Request::Command {
                community,
                kind,
                channel,
                send,
                reply,
            },
            self.inner.timeout,
            kind,
        )?;
        let v = crate::named::answer(kind, r)?;
        self.with_cache(|cache| crate::named::settle(cache, community, kind, &v));
        Ok(v)
    }

    /// Builds a command body from JSON (the specification's field names) and sends it.
    pub(crate) fn command_json<B>(
        &self,
        community: CommunityId,
        channel: Option<ChannelId>,
        body: serde_json::Value,
    ) -> Result<B::Response>
    where
        B: Body + Send + 'static,
        B::Response: serde::de::DeserializeOwned,
    {
        let body: B = serde_json::from_value(body)
            .map_err(|e| Error::Protocol(format!("{}: {e}", B::NAME)))?;
        self.command(community, channel, body)
    }

    /// Stops the driver and the SimpleX client after saving state. Other clones stop too.
    pub fn close(&self) {
        let _ = self.inner.requests.send(Request::Stop);
        if let Some(h) = self
            .inner
            .driver
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = h.join();
        }
        self.inner.simplex.close();
    }
}
