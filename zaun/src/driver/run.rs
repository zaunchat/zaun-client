//! The driver loop: SimpleX events, requests and a 100 ms tick, then every queued frame out.

use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::thread::JoinHandle;
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
use crossbeam_channel::{Receiver, select, unbounded};
use crossbeam_channel::{Sender, TrySendError};
use simplex_client::engine::Clock;
use zaun_community_protocol::client::SessionState;

use super::moves::Move;
#[cfg(not(target_arch = "wasm32"))]
use super::state::Request;
use super::state::{DownloadWait, Link, Pending, Purpose, Shared, UploadWait};
use crate::event::Event;
use crate::store::Store;
#[cfg(not(target_arch = "wasm32"))]
use crate::wire;
use crate::wire::Wire;
use zaun_community_protocol::ids::{AttachmentId, CommunityId};

/// How often session timers are polled while anything is connected or connecting.
pub(crate) const TICK: Duration = Duration::from_millis(100);

/// Inputs handled in one pass before its frames go (`take_waiting`): enough for a burst,
/// few enough that a flood of them still sends now and then.
#[cfg(not(target_arch = "wasm32"))]
const TAKEN_AT_ONCE: usize = 256;
/// How often changed cursors are written to `state.json`.
const SAVE_EVERY_MS: u64 = 1_000;

pub(crate) struct Driver {
    pub(crate) sx: crate::sx::Sx,
    pub(crate) store: Store,
    pub(crate) cache: Shared,
    /// Pinned member key hashes; the driver alone writes them, into `state.json`.
    pub(crate) pins: crate::pins::Book,
    /// Voice sessions, by community: they take the host's voice events.
    pub(crate) voice: crate::voice::Routes,
    /// Sync traffic counts, read by the client handle.
    pub(crate) stats: crate::sync_stats::Shared,
    pub(crate) out: Sender<Event>,
    /// Links by SimpleX friend id; one leaves when its connection closes or the member is
    /// removed.
    pub(crate) links: HashMap<i64, Link>,
    pub(crate) pending: Option<Pending>,
    pub(crate) join_timeout_ms: u64,
    pub(crate) uploads: HashMap<AttachmentId, UploadWait>,
    /// Relay uploads by upload name. Eviction: each leaves once released or failed, when the
    /// caller gives up (`Request::ForgetRelay`), or at its deadline (`expire_relays`).
    pub(crate) relays: HashMap<String, super::relay::RelayWait>,
    pub(crate) downloads: HashMap<AttachmentId, DownloadWait>,
    /// Big expression images asked for (§8.16), by hash. Eviction: each leaves when its file
    /// arrives or fails, or when the caller gives up (`Request::ForgetImage`).
    pub(crate) images: HashMap<[u8; 32], super::image_files::ImageWait>,
    /// Communities following their owner to a new host.
    pub(crate) moves: HashMap<CommunityId, Move>,
    /// Posts on their way (`send_pending`), stored until the host accepts them.
    pub(crate) outbox: super::outbox::Outbox,
    /// The outbox as the client handle reads it.
    pub(crate) outbox_view: super::outbox::Shared,
    /// Rate limits: holds, pacing and the commands waiting for them (driver/rate.rs).
    pub(crate) rate: super::rate::Rate,
    clock: crate::sx::WallClock,
    last_save_ms: u64,
    /// presence: the wished presence and where it still has to go (driver/presence.rs).
    pub(crate) presence_out: super::presence::PresenceOut,
    /// typing: when each channel's last typing signal went (driver/typing.rs).
    pub(crate) typing_out: super::typing::TypingOut,
    /// typing: the channel viewed per community and where it still has to go
    /// (driver/viewing.rs).
    pub(crate) viewing_out: super::viewing::ViewingOut,
    /// No SimpleX relay is reachable: nothing is judged broken meanwhile.
    pub(crate) offline: bool,
    /// Encrypted channels: each community's MLS state and opened messages.
    pub(crate) e2ee: crate::e2ee::Shared,
    /// Encrypted channels: rosters to fetch again at a time (a commit another member may make
    /// first), by community and channel.
    pub(crate) e2ee_due: HashMap<(CommunityId, zaun_community_protocol::ids::ChannelId), u64>,
    /// SimpleX's last refusal of a request, for the connection details.
    pub(crate) last_refusal: Option<String>,
    /// Direct messages between people: invitations being made, requests made.
    pub(crate) dm: super::contacts::DmState,
}

/// What the driver shares with the [`Client`](crate::Client) handle.
pub(crate) struct Shares {
    pub(crate) cache: Shared,
    pub(crate) pins: crate::pins::Book,
    pub(crate) voice: crate::voice::Routes,
    pub(crate) stats: crate::sync_stats::Shared,
    pub(crate) outbox: super::outbox::Shared,
    pub(crate) rate: super::rate::View,
    pub(crate) e2ee: crate::e2ee::Shared,
}

impl Driver {
    pub(crate) fn new(
        sx: crate::sx::Sx,
        store: Store,
        shares: Shares,
        out: Sender<Event>,
        join_timeout_ms: u64,
    ) -> Self {
        let Shares {
            cache,
            pins,
            voice,
            stats,
            outbox: outbox_view,
            rate,
            e2ee,
        } = shares;
        Self {
            sx,
            store,
            cache,
            pins,
            voice,
            stats,
            out,
            links: HashMap::new(),
            pending: None,
            join_timeout_ms,
            uploads: HashMap::new(),
            relays: HashMap::new(),
            downloads: HashMap::new(),
            images: HashMap::new(),
            moves: HashMap::new(),
            outbox: super::outbox::Outbox::default(),
            outbox_view,
            rate: super::rate::Rate::new(rate),
            clock: crate::sx::WallClock::default(),
            last_save_ms: 0,
            presence_out: super::presence::PresenceOut::default(),
            typing_out: super::typing::TypingOut::default(),
            viewing_out: super::viewing::ViewingOut::default(),
            offline: false,
            last_refusal: None,
            e2ee,
            e2ee_due: HashMap::new(),
            dm: super::contacts::DmState::default(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    /// Whether anything waits on the session timers: a connection, a join or creation under
    /// way, a move, or a transfer.
    pub(crate) fn active(&self) -> bool {
        !self.links.is_empty()
            || self.pending.is_some()
            || !self.moves.is_empty()
            || !self.uploads.is_empty()
            || !self.relays.is_empty()
            || !self.downloads.is_empty()
    }
}

/// Starts the driver thread and the SimpleX event reader.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn(
    sx: simplex_client::Client,
    store: Store,
    shares: Shares,
    out: Sender<Event>,
    (requests, restored): (Receiver<Request>, Sender<()>),
    join_timeout_ms: u64,
    all_channels: bool,
) -> std::io::Result<JoinHandle<()>> {
    let (wire_tx, wire_rx) = unbounded();
    let events = sx.events();
    std::thread::Builder::new()
        .name("zaun-client-rx".into())
        .spawn(move || {
            for e in events {
                if wire_tx.send(wire::classify(e)).is_err() {
                    return;
                }
            }
        })?;
    let mut driver = Driver::new(sx, store, shares, out, join_timeout_ms);
    driver.viewing_out.all_channels = all_channels;
    std::thread::Builder::new()
        .name("zaun-client".into())
        .spawn(move || {
            driver.restore();
            let _ = restored.send(());
            driver.run(&wire_rx, &requests);
        })
}

impl Driver {
    pub(crate) fn now(&self) -> u64 {
        u64::try_from(self.clock.wall_ms()).unwrap_or(0)
    }

    /// Reports an event; when the application has stopped reading and the queue is full the
    /// event is dropped (the cache already holds its effect).
    pub(crate) fn emit(&self, event: Event) {
        if let Err(TrySendError::Full(_)) = self.out.try_send(event) {
            // Nothing else to do: blocking here would stall every community.
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run(&mut self, wire: &Receiver<Wire>, requests: &Receiver<Request>) {
        loop {
            select! {
                recv(wire) -> e => match e {
                    Ok(Wire::Exited) | Err(_) => break,
                    Ok(e) => self.on_wire(e),
                },
                recv(requests) -> r => match r {
                    Ok(Request::Stop) | Err(_) => break,
                    Ok(r) => self.on_request(r),
                },
                default(TICK) => {}
            }
            if !self.take_waiting(wire, requests) {
                break;
            }
            self.tick();
            self.flush();
        }
        self.save_all(true);
    }

    /// Handles what else is already waiting before the frames go, as the WebAssembly driver
    /// does: frames made together then leave together, in as few SimpleX messages as fit
    /// (specification §5.4), and posts sent in a burst are not a relay round trip each at the
    /// host, which takes a connection's messages one at a time. At most [`TAKEN_AT_ONCE`];
    /// `false` when the client stops.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn take_waiting(
        &mut self,
        wire: &Receiver<Wire>,
        requests: &Receiver<Request>,
    ) -> bool {
        for _ in 0..TAKEN_AT_ONCE {
            if let Ok(r) = requests.try_recv() {
                if matches!(r, Request::Stop) {
                    return false;
                }
                self.on_request(r);
            } else if let Ok(e) = wire.try_recv() {
                if matches!(e, Wire::Exited) {
                    return false;
                }
                self.on_wire(e);
            } else {
                break;
            }
        }
        true
    }

    pub(crate) fn on_wire(&mut self, event: Wire) {
        match event {
            Wire::Opened(friend, pq) => self.opened(friend, pq),
            Wire::Changed(friend, pq) => self.changed(friend, pq),
            Wire::Frame(friend, text) => self.frame(friend, &text),
            Wire::Closed(friend) => self.closed(friend),
            Wire::Offline(offline) => {
                // Resends wait while no relay is reachable (they would only queue behind
                // the first copy), and an initial delay after one is again.
                let now = self.now();
                for link in self.links.values_mut() {
                    link.session.set_transport(!offline, now);
                    // Back online: a wait for the welcome starts again.
                    if !offline && link.health.problem.is_none() {
                        link.health.waiting_since = link.health.waiting_since.map(|_| now);
                    }
                }
                self.offline = offline;
                if !offline {
                    self.rate_reconnected(None, now);
                }
                self.emit(Event::Offline(offline));
            }
            Wire::FileOffered {
                friend,
                item,
                caption,
                size,
            } => self.file_offered(friend, item, &caption, size),
            Wire::FileArrived { friend, item, path } => self.file_arrived(friend, item, &path),
            Wire::FileFailed { friend, item } => self.file_failed(friend, item),
            Wire::FileSendEnded {
                friend,
                caption,
                ok,
            } => self.file_sent(friend, &caption, ok),
            Wire::Upload { name, state } => self.upload_told(&name, state),
            Wire::UploadProgress { name, sent, total } => self.relay_progress(&name, sent, total),
            Wire::FileSendProgress {
                friend,
                caption,
                percent,
                size,
            } => self.send_progress(friend, &caption, percent, size),
            Wire::FileProgress {
                friend,
                item,
                percent,
            } => self.file_progress(friend, item, percent),
            Wire::Sync(friend, status) => self.sync_told(friend, status),
            Wire::Undecryptable(friend) => self.undecryptable(friend),
            Wire::Refused(detail) => {
                self.emit(Event::Warning(format!(
                    "SimpleX refused a request: {detail}"
                )));
                self.invite_refused(&detail);
                self.last_refusal = Some(detail);
            }
            Wire::Contact { friend, removed } => self.contact_told(*friend, removed),
            Wire::Direct {
                message,
                update,
                rest,
            } => self.direct_told(message, update, *rest),
            Wire::AddressRequest(r) => self.address_request(r),
            Wire::Invite(link) => self.invite_made(link),
            Wire::Exited | Wire::Ignored => {}
        }
    }

    fn frame(&mut self, friend: i64, text: &str) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        // Without post-quantum nothing is taken (`changed`): the host sends it again.
        if link.pq_off_since.is_some() {
            return;
        }
        self.stats.received();
        link.health.last_heard = Some(now);
        if *link.session.state() == SessionState::AwaitingWelcome {
            link.welcome_peek.feed(text, now);
        }
        let events = link.session.receive(text, now);
        for e in events {
            self.on_session(friend, e);
        }
    }

    pub(crate) fn tick(&mut self) {
        self.dm_tick();
        let now = self.now();
        let friends: Vec<i64> = self.links.keys().copied().collect();
        for friend in friends {
            let events = match self.links.get_mut(&friend) {
                Some(link) => link.session.poll_timeouts(now),
                None => continue,
            };
            for e in events {
                self.on_session(friend, e);
            }
        }
        let total = self.links.values().fold(Default::default(), |t, l| {
            crate::sync_stats::add(t, l.session.stats())
        });
        self.stats.sessions(total);
        self.rate_tick(now);
        self.e2ee_tick(now);
        self.expire(now);
        self.expire_relays(now);
        self.pq_timeouts(now);
        self.repair_tick(now);
        self.flush_presence(now);
        self.flush_viewing(now);
        self.try_moves();
        self.save_all(false);
    }

    /// Closes each join or move whose post-quantum did not come back in time (`changed`). A
    /// saved community's connection is kept and repaired instead (`repair.rs`): closing it
    /// would delete the member's only connection to the host.
    fn pq_timeouts(&mut self, now: u64) {
        let gone: Vec<i64> = self
            .links
            .values()
            .filter(|l| {
                !(l.community.is_some() && matches!(l.purpose, None | Some(Purpose::Resume)))
                    && l.pq_off_since
                        .is_some_and(|t| now >= t.saturating_add(super::connect::PQ_WAIT_MS))
            })
            .map(|l| l.friend)
            .collect();
        for friend in gone {
            let _ = self.sx.remove_friend(friend);
            self.closed(friend);
        }
    }

    /// Sends every queued frame, in order per connection: a connection's frames go together,
    /// in as few SimpleX messages as they fit (specification §5.4).
    pub(crate) fn flush(&mut self) {
        for link in self.links.values_mut() {
            // Without post-quantum nothing goes: the texts wait, the newest kept (`changed`).
            if link.pq_off_since.is_some() {
                link.session.hold_transmit(super::connect::PQ_HELD_TEXTS);
                continue;
            }
            let texts = link.session.drain_transmit();
            if texts.is_empty() {
                continue;
            }
            self.stats.sent(texts.len());
            if crate::sx::send_frames(&self.sx, link.friend, &texts).is_err() {
                // The session retries unanswered requests; a refused send is one of them.
            }
        }
    }

    /// Writes changed cursors at most once a second, or all of them when stopping.
    pub(crate) fn save_all(&mut self, force: bool) {
        let now = self.now();
        if !force && now < self.last_save_ms + SAVE_EVERY_MS {
            return;
        }
        self.last_save_ms = now;
        let friends: Vec<i64> = self.links.keys().copied().collect();
        for friend in friends {
            if self.links.get(&friend).is_some_and(|l| l.dirty || force) {
                self.save(friend);
            }
        }
    }
}
