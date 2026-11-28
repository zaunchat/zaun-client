//! The media thread of one stay: a str0m connection per other participant over one UDP
//! socket, the roster and keys, and the frames in and out.
//!
//! str0m is sans-IO: every change to a connection is followed by draining its output until it
//! asks for a timeout. The thread waits on one channel for the network, the host's voice
//! events, the application's frames and the next timeout, whichever comes first.
//!
//! When the stay relays (the default), the thread first takes a TURN allocation and offers
//! only its relayed address; every datagram then leaves through [`Wire`] to the TURN server.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input as RtcInput, Output, Rtc, RtcConfig};
use zaun_community_protocol::command::object::{Opaque, VoiceParticipant};
use zaun_community_protocol::command::voice::{Joined, Signal as SignalBody};
use zaun_community_protocol::event::{VoiceKeys, VoiceLeft, VoiceSignal};
use zaun_community_protocol::ids::{MemberId, VoiceSessionId};

use super::VoiceEvent;
use super::keys::{AddError, StayKeys};
use super::policy::{self, Paths};
use super::relay::{Relay, RelayNews, TurnServer, Wire};
use super::signal::Signal;
use super::worker::Cmd;

/// How long a new epoch waits before sealing, so peers can install it first (RFC 9605
/// §4.4.1): the host relays keys in about a tenth of a second.
const ACTIVATE_AFTER: Duration = Duration::from_millis(400);
/// Signals kept for a voice session not yet known (it joins in the same breath).
const EARLY_SIGNALS: usize = 8;
/// Voice sessions whose early signals are kept.
const EARLY_SESSIONS: usize = 16;
/// The longest the thread sleeps without a reason.
const IDLE: Duration = Duration::from_millis(500);
/// How long one TURN server has to give an allocation.
const ALLOCATE_EACH: Duration = Duration::from_secs(4);
/// How long all of them have.
pub(crate) const ALLOCATE_WITHIN: Duration = Duration::from_secs(8);

/// What the media thread hears.
pub(crate) enum Input {
    Udp {
        from: SocketAddr,
        data: Vec<u8>,
    },
    Joined(VoiceParticipant),
    Updated(VoiceParticipant),
    Left(VoiceLeft),
    Signal(VoiceSignal),
    Keys(VoiceKeys),
    /// One Opus packet and the samples (48 kHz) it holds.
    Audio {
        frame: Vec<u8>,
        samples: u32,
    },
    SetSelf {
        mute: Option<bool>,
        deaf: Option<bool>,
    },
    HostGone,
    Stop,
}

/// Why no allocation was taken.
enum Allocation {
    /// Every server failed or timed out; the text names no address or secret.
    Failed(String),
    /// The stay ended first.
    Stopped,
}

/// What a stay starts with.
pub(crate) struct Start {
    pub(crate) me: MemberId,
    pub(crate) joined: Joined,
    pub(crate) keys: StayKeys,
    pub(crate) paths: Paths,
    /// The TURN servers to try in order, when `paths.relay`.
    pub(crate) turn: Vec<TurnServer>,
    /// Said to the application once the stay begins (a relay this client cannot use).
    pub(crate) notice: Option<String>,
    pub(crate) host_ip: Option<IpAddr>,
    pub(crate) self_mute: bool,
    pub(crate) self_deaf: bool,
    /// Wall time in ms (key packages and sender keys are stamped with it).
    pub(crate) wall: Box<dyn Fn() -> u64 + Send>,
}

#[allow(
    clippy::disallowed_methods,
    reason = "str0m is driven by std Instants; the media thread keeps its own time"
)]
fn now() -> Instant {
    Instant::now()
}

/// One media connection.
struct Link {
    member: MemberId,
    rtc: Rtc,
    mid: Option<Mid>,
    pending: Option<SdpPendingOffer>,
    connected: bool,
    timeout: Instant,
}

/// Where a connection's output goes.
struct Out<'a> {
    events: &'a Sender<VoiceEvent>,
}

impl Out<'_> {
    fn emit(&self, e: VoiceEvent) {
        // A full queue drops the event: blocking would stall the media of everyone.
        let _ = self.events.try_send(e);
    }
}

struct Media {
    me: MemberId,
    my_session: VoiceSessionId,
    keys: StayKeys,
    paths: Paths,
    socket: Arc<UdpSocket>,
    local: SocketAddr,
    turn: Vec<TurnServer>,
    /// The TURN server the stay talks to, once one was chosen.
    turn_server: Option<SocketAddr>,
    relay: Option<Relay>,
    relay_lost: bool,
    /// The TURN client's clock starts here.
    base: Instant,
    links: BTreeMap<VoiceSessionId, Link>,
    early: BTreeMap<VoiceSessionId, Vec<Signal>>,
    self_mute: bool,
    self_deaf: bool,
    server_mute: bool,
    server_deaf: bool,
    can_speak: bool,
    activate_at: Option<Instant>,
    rtp: u64,
    events: Sender<VoiceEvent>,
    cmds: Sender<Cmd>,
    can_send: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wall: Box<dyn Fn() -> u64 + Send>,
}

/// Starts the media thread and the socket reader. `ready` hears once whether the stay could
/// start: with a relay, only after the allocation is up.
pub(crate) fn spawn(
    start: Start,
    tx: Sender<Input>,
    rx: Receiver<Input>,
    events: Sender<VoiceEvent>,
    cmds: Sender<Cmd>,
    can_send: Arc<AtomicBool>,
    ready: Sender<Result<(), String>>,
) -> Result<Vec<JoinHandle<()>>, String> {
    // A relayed stay sends from the address that reaches its first TURN server.
    let ip = start
        .host_ip
        .or_else(|| {
            start
                .turn
                .first()
                .filter(|_| start.paths.relay)
                .and_then(|s| super::relay::route_ip(s.addr))
        })
        .or_else(default_ip)
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let socket = UdpSocket::bind(SocketAddr::new(ip, 0)).map_err(|e| format!("socket: {e}"))?;
    let local = socket.local_addr().map_err(|e| format!("socket: {e}"))?;
    let socket = Arc::new(socket);
    let stop = Arc::new(AtomicBool::new(false));
    let reader = spawn_reader(Arc::clone(&socket), tx, Arc::clone(&stop))
        .map_err(|e| format!("thread: {e}"))?;
    let me_part = start
        .joined
        .participants
        .iter()
        .find(|p| p.member_id == start.me);
    let turn = start
        .turn
        .into_iter()
        .filter(|s| s.addr.is_ipv4() == local.is_ipv4())
        .collect();
    let mut media = Media {
        me: start.me,
        my_session: start.joined.voice_session,
        keys: start.keys,
        paths: start.paths,
        socket,
        local,
        turn,
        turn_server: None,
        relay: None,
        relay_lost: false,
        base: now(),
        links: BTreeMap::new(),
        early: BTreeMap::new(),
        self_mute: start.self_mute,
        self_deaf: start.self_deaf,
        server_mute: me_part.is_some_and(|p| p.server_mute),
        server_deaf: me_part.is_some_and(|p| p.server_deaf),
        can_speak: me_part.is_none_or(|p| p.can_speak),
        activate_at: None,
        rtp: 0,
        events,
        cmds,
        can_send,
        stop: Arc::clone(&stop),
        wall: start.wall,
    };
    let joined = start.joined;
    let mut notice = start.notice;
    let thread = std::thread::Builder::new()
        .name("zaun-voice-media".into())
        .spawn(move || {
            let mut held = Vec::new();
            let started = if media.paths.relay {
                match media.allocate(&rx, &mut held) {
                    Ok(()) => Ok(()),
                    // The application accepted a direct path, and the host allows one.
                    Err(Allocation::Failed(text)) if media.paths.host => {
                        media.paths = Paths::DIRECT;
                        notice = Some(format!("{text}; using the direct path only"));
                        Ok(())
                    }
                    Err(Allocation::Failed(text)) => Err(text),
                    Err(Allocation::Stopped) => {
                        Err("the stay ended while its relay was being set up".into())
                    }
                }
            } else {
                Ok(())
            };
            let ok = started.is_ok();
            let _ = ready.send(started);
            if ok {
                if let Some(text) = notice {
                    media.emit(VoiceEvent::Warning(text));
                }
                media.begin(&joined);
                media.run(&rx, held);
            }
            media.stop.store(true, Ordering::Relaxed);
            media.can_send.store(false, Ordering::Relaxed);
            for link in media.links.values_mut() {
                link.rtc.disconnect();
            }
            media.release_relay();
        })
        .map_err(|e| {
            stop.store(true, Ordering::Relaxed);
            format!("thread: {e}")
        })?;
    Ok(vec![thread, reader])
}

/// The one way out of the socket (see [`Wire`]).
const fn wire(socket: &UdpSocket, paths: Paths, turn: Option<SocketAddr>) -> Wire<'_> {
    Wire {
        socket,
        direct: paths.host,
        turn,
    }
}

impl Media {
    fn out(&self) -> Out<'_> {
        Out {
            events: &self.events,
        }
    }

    /// Takes an allocation on the first TURN server that gives one. Inputs that arrive
    /// meanwhile are kept in `held` for [`run`](Self::run); nothing is offered before.
    fn allocate(&mut self, rx: &Receiver<Input>, held: &mut Vec<Input>) -> Result<(), Allocation> {
        let all_by = now() + ALLOCATE_WITHIN;
        let servers = std::mem::take(&mut self.turn);
        if servers.is_empty() {
            return Err(Allocation::Failed(
                "no TURN relay of the host is reachable over this device's network".into(),
            ));
        }
        for server in &servers {
            self.turn_server = Some(server.addr);
            let mut relay = Relay::allocate(self.local, server, self.base);
            let give_up = (now() + ALLOCATE_EACH).min(all_by);
            loop {
                let t = now();
                let news = relay.drive(&wire(&self.socket, self.paths, self.turn_server), t);
                if news.iter().any(|n| matches!(n, RelayNews::Allocated(_))) {
                    self.relay = Some(relay);
                    return Ok(());
                }
                if news.contains(&RelayNews::Failed) || t >= give_up {
                    break;
                }
                let wake = relay.wake().unwrap_or(t + IDLE).min(give_up);
                match rx.recv_timeout(wake.saturating_duration_since(t)) {
                    Ok(Input::Udp { from, data }) if from == server.addr => {
                        let _ = relay.recv(from, self.local, &data, now());
                    }
                    // Nothing else may reach a stay that has not offered anything yet.
                    Ok(Input::Udp { .. }) | Err(RecvTimeoutError::Timeout) => {}
                    Ok(Input::Stop) | Err(RecvTimeoutError::Disconnected) => {
                        return Err(Allocation::Stopped);
                    }
                    Ok(other) => held.push(other),
                }
            }
            if now() >= all_by {
                break;
            }
        }
        self.turn_server = None;
        Err(Allocation::Failed(
            "the host's TURN relay gave no allocation (unreachable, or it refused the \
             credentials)"
                .into(),
        ))
    }

    /// Runs the relay's timers and sends what it has due.
    fn drive_relay(&mut self) {
        let Some(relay) = self.relay.as_mut() else {
            return;
        };
        let news = relay.drive(&wire(&self.socket, self.paths, self.turn_server), now());
        for n in news {
            match n {
                RelayNews::Failed => self.relay_lost = true,
                RelayNews::PermissionRefused => {
                    let _ = self.events.try_send(VoiceEvent::Warning(
                        "the media relay refused to reach a participant".into(),
                    ));
                }
                RelayNews::Allocated(_) => {}
            }
        }
    }

    fn release_relay(&mut self) {
        if let Some(relay) = self.relay.as_mut() {
            relay.release(&wire(&self.socket, self.paths, self.turn_server), now());
        }
    }

    /// Lets every address in a peer's candidates reach the allocation.
    fn permit(&mut self, candidates: &[Candidate]) {
        if let Some(relay) = self.relay.as_mut() {
            let t = now();
            for c in candidates {
                relay.permit(c.addr().ip(), t);
            }
        }
    }

    fn emit(&self, e: VoiceEvent) {
        self.out().emit(e);
    }

    fn update_can_send(&self) {
        let ok = !self.self_mute && !self.server_mute && self.can_speak;
        self.can_send.store(ok, Ordering::Relaxed);
    }

    fn deafened(&self) -> bool {
        self.self_deaf || self.server_deaf
    }

    /// The participants already in the channel: verify each and offer it a connection.
    fn begin(&mut self, joined: &Joined) {
        self.update_can_send();
        for p in &joined.participants {
            if p.voice_session == self.my_session || p.member_id == self.me {
                continue;
            }
            if self.add_peer(p) {
                self.offer(p.voice_session);
            }
        }
        self.rekey();
    }

    fn add_peer(&mut self, p: &VoiceParticipant) -> bool {
        match self.keys.add(p) {
            Ok(true) => {
                let link = Link {
                    member: p.member_id,
                    rtc: self.new_rtc(),
                    mid: None,
                    pending: None,
                    connected: false,
                    timeout: now(),
                };
                self.links.insert(p.voice_session, link);
                true
            }
            Ok(false) => false,
            Err(e) => {
                self.emit(refusal(p.member_id, e));
                false
            }
        }
    }

    fn new_rtc(&self) -> Rtc {
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, false)
            .build(now());
        if let Some(relayed) = self.relay.as_ref().and_then(Relay::relayed)
            && let Ok(c) = Candidate::relayed(relayed, self.local, "udp")
            && policy::admits(self.paths, &c)
        {
            rtc.add_local_candidate(c);
        }
        if let Ok(c) = Candidate::host(self.local, "udp")
            && policy::admits(self.paths, &c)
        {
            rtc.add_local_candidate(c);
        }
        rtc
    }

    fn send_signal(&self, to: MemberId, session: VoiceSessionId, s: &Signal) {
        let Some(data) = s.encode() else {
            return self.emit(VoiceEvent::Warning("a signal was too large to send".into()));
        };
        let _ = self.cmds.send(Cmd::Signal(SignalBody {
            to,
            voice_session: session,
            data: Opaque(data),
        }));
    }

    /// The newcomer offers a connection to a participant already there.
    fn offer(&mut self, session: VoiceSessionId) {
        let paths = self.paths;
        let Some(link) = self.links.get_mut(&session) else {
            return;
        };
        let mut change = link.rtc.sdp_api();
        let mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let Some((offer, pending)) = change.apply() else {
            return;
        };
        link.mid = Some(mid);
        link.pending = Some(pending);
        let sdp = policy::filter_sdp(paths, &offer.to_sdp_string());
        let member = link.member;
        self.drain(session);
        self.send_signal(member, session, &Signal::Offer { sdp });
    }

    fn rekey(&mut self) {
        if !self.keys.needs_rekey() {
            return;
        }
        match self.keys.rekey((self.wall)()) {
            Ok((epoch, body)) => {
                match body {
                    Some(body) => {
                        let _ = self.cmds.send(Cmd::Keys(body));
                        self.activate_at = Some(now() + ACTIVATE_AFTER);
                    }
                    None => {
                        self.keys.activate();
                        self.activate_at = None;
                    }
                }
                self.emit(VoiceEvent::Rekeyed(epoch));
            }
            Err(e) => self.emit(VoiceEvent::Warning(format!("rekey failed: {e}"))),
        }
    }

    fn run(&mut self, rx: &Receiver<Input>, held: Vec<Input>) {
        for input in held {
            if !self.step(input) {
                return;
            }
        }
        loop {
            self.drive_relay();
            if self.relay_lost && !self.paths.host {
                // Never fall back to a direct path: the stay ends.
                self.emit(VoiceEvent::Warning(
                    "the media relay ended the allocation".into(),
                ));
                return self.emit(VoiceEvent::Ended {
                    reason: None,
                    moved_to: None,
                });
            }
            let t = now();
            let deadline = self
                .links
                .values()
                .map(|l| l.timeout)
                .chain(self.activate_at)
                .chain(self.relay.as_ref().and_then(Relay::wake))
                .min()
                .unwrap_or(t + IDLE)
                .min(t + IDLE);
            let wait = deadline.saturating_duration_since(t);
            match rx.recv_timeout(wait) {
                Ok(input) => {
                    if !self.step(input) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.on_time();
        }
    }

    /// Acts on one input; `false` when the stay is over.
    fn step(&mut self, input: Input) -> bool {
        match input {
            Input::Stop => false,
            Input::HostGone => {
                self.emit(VoiceEvent::Ended {
                    reason: None,
                    moved_to: None,
                });
                false
            }
            // Only this stay's own end: leaving another channel to join this one names the old one.
            Input::Left(l) if l.voice_session == self.my_session => {
                self.emit(VoiceEvent::Ended {
                    reason: Some(l.reason),
                    moved_to: l.moved_to,
                });
                false
            }
            input => {
                self.on_input(input);
                true
            }
        }
    }

    fn on_input(&mut self, input: Input) {
        match input {
            Input::Udp { from, data } => self.on_udp(from, &data),
            Input::Joined(p) => {
                if p.member_id != self.me && self.add_peer(&p) {
                    self.take_early(p.voice_session);
                    self.rekey();
                }
                self.emit(VoiceEvent::Joined(public(p)));
            }
            Input::Updated(p) => {
                if p.member_id == self.me {
                    self.server_mute = p.server_mute;
                    self.server_deaf = p.server_deaf;
                    self.can_speak = p.can_speak;
                    self.update_can_send();
                }
                self.emit(VoiceEvent::Updated(public(p)));
            }
            Input::Left(l) => {
                if let Some(mut link) = self.links.remove(&l.voice_session) {
                    link.rtc.disconnect();
                }
                self.early.remove(&l.voice_session);
                if self.keys.remove(&l.voice_session).is_some() {
                    self.rekey();
                }
                self.emit(VoiceEvent::Left {
                    member: l.member_id,
                    reason: l.reason,
                });
            }
            Input::Signal(s) => match Signal::decode(s.data.as_bytes()) {
                Some(signal) if self.links.contains_key(&s.voice_session) => {
                    self.on_signal(s.voice_session, signal);
                }
                Some(signal) => self.keep_early(s.voice_session, signal),
                None => self.emit(VoiceEvent::Warning("a signal did not decode".into())),
            },
            Input::Keys(k) => {
                if let Err(e) = self.keys.accept(
                    &k.voice_session,
                    k.sender_keys.as_bytes(),
                    k.wrapped.as_bytes(),
                ) {
                    self.emit(VoiceEvent::Warning(format!(
                        "a participant's keys were refused ({e})"
                    )));
                }
            }
            Input::Audio { frame, samples } => self.send_frame(&frame, samples),
            Input::SetSelf { mute, deaf } => {
                self.self_mute = mute.unwrap_or(self.self_mute);
                self.self_deaf = deaf.unwrap_or(self.self_deaf);
                self.update_can_send();
            }
            Input::HostGone | Input::Stop => {}
        }
    }

    fn keep_early(&mut self, session: VoiceSessionId, signal: Signal) {
        if !self.early.contains_key(&session) && self.early.len() >= EARLY_SESSIONS {
            return;
        }
        let list = self.early.entry(session).or_default();
        if list.len() < EARLY_SIGNALS {
            list.push(signal);
        }
    }

    fn take_early(&mut self, session: VoiceSessionId) {
        for s in self.early.remove(&session).unwrap_or_default() {
            self.on_signal(session, s);
        }
    }

    fn on_signal(&mut self, session: VoiceSessionId, signal: Signal) {
        let paths = self.paths;
        if !self.links.contains_key(&session) {
            return;
        }
        // A peer's candidates are its own choice; the relay needs a permission for each.
        let theirs = match &signal {
            Signal::Offer { sdp } | Signal::Answer { sdp } => policy::candidates(sdp),
            Signal::Candidate { c } => Candidate::from_sdp_string(c).into_iter().collect(),
        };
        self.permit(&theirs);
        let Some(link) = self.links.get_mut(&session) else {
            return;
        };
        let member = link.member;
        let reply = match signal {
            Signal::Offer { sdp } => {
                match SdpOffer::from_sdp_string(&sdp)
                    .map_err(|e| e.to_string())
                    .and_then(|o| {
                        link.rtc
                            .sdp_api()
                            .accept_offer(o)
                            .map_err(|e| e.to_string())
                    }) {
                    Ok(answer) => Some(Signal::Answer {
                        sdp: policy::filter_sdp(paths, &answer.to_sdp_string()),
                    }),
                    Err(e) => {
                        self.emit(VoiceEvent::Warning(format!("an offer was refused: {e}")));
                        return;
                    }
                }
            }
            Signal::Answer { sdp } => {
                let Some(pending) = link.pending.take() else {
                    return;
                };
                if let Err(e) = SdpAnswer::from_sdp_string(&sdp)
                    .map_err(|e| e.to_string())
                    .and_then(|a| {
                        link.rtc
                            .sdp_api()
                            .accept_answer(pending, a)
                            .map_err(|e| e.to_string())
                    })
                {
                    self.emit(VoiceEvent::Warning(format!("an answer was refused: {e}")));
                    return;
                }
                None
            }
            Signal::Candidate { c } => {
                if let Ok(cand) = Candidate::from_sdp_string(&c) {
                    link.rtc.add_remote_candidate(cand);
                }
                None
            }
        };
        self.drain(session);
        if let Some(reply) = reply {
            self.send_signal(member, session, &reply);
        }
    }

    fn on_udp(&mut self, from: SocketAddr, data: &[u8]) {
        if self.turn_server == Some(from) {
            let Some(relay) = self.relay.as_mut() else {
                return;
            };
            let Some(relayed) = relay.relayed() else {
                return;
            };
            for (peer, bytes) in relay.recv(from, self.local, data, now()) {
                self.feed(peer, relayed, &bytes);
            }
            return;
        }
        // Relayed only: nothing but the TURN server may reach this stay.
        if self.paths.host {
            self.feed(from, self.local, data);
        }
    }

    /// Hands a datagram that arrived at `to` (the socket, or the relayed address) to its
    /// connection.
    fn feed(&mut self, from: SocketAddr, to: SocketAddr, data: &[u8]) {
        let t = now();
        let Ok(r) = Receive::new(Protocol::Udp, from, to, data) else {
            return;
        };
        let input = RtcInput::Receive(t, r);
        let Some(session) = self
            .links
            .iter()
            .find(|(_, l)| l.rtc.accepts(&input))
            .map(|(s, _)| *s)
        else {
            return;
        };
        if let Some(link) = self.links.get_mut(&session)
            && link.rtc.handle_input(input).is_err()
        {
            // A stray or damaged datagram is the network's, not a reason to end the stay.
        }
        self.drain(session);
    }

    fn on_time(&mut self) {
        let t = now();
        if self.activate_at.is_some_and(|a| a <= t) {
            self.keys.activate();
            self.activate_at = None;
        }
        let due: Vec<VoiceSessionId> = self
            .links
            .iter()
            .filter(|(_, l)| l.timeout <= t)
            .map(|(s, _)| *s)
            .collect();
        for session in due {
            if let Some(link) = self.links.get_mut(&session) {
                let _ = link.rtc.handle_input(RtcInput::Timeout(t));
            }
            self.drain(session);
        }
    }

    fn send_frame(&mut self, frame: &[u8], samples: u32) {
        if !self.can_send.load(Ordering::Relaxed) {
            return;
        }
        let Ok(sealed) = self.keys.seal(frame) else {
            // No epoch active yet: the first key is still on its way to the peers.
            return;
        };
        let time = MediaTime::new(self.rtp, Frequency::FORTY_EIGHT_KHZ);
        self.rtp = self.rtp.wrapping_add(u64::from(samples));
        let sealed: Arc<[u8]> = sealed.into();
        let t = now();
        let sessions: Vec<VoiceSessionId> = self
            .links
            .iter()
            .filter(|(_, l)| l.connected && l.mid.is_some())
            .map(|(s, _)| *s)
            .collect();
        for session in sessions {
            if let Some(link) = self.links.get_mut(&session)
                && let Some(mid) = link.mid
                && let Some(writer) = link.rtc.writer(mid)
            {
                let pt = writer
                    .payload_params()
                    .find(|p| p.spec().codec == Codec::Opus)
                    .map(|p| p.pt());
                if let Some(pt) = pt {
                    let _ = writer.write(pt, t, time, Arc::clone(&sealed));
                }
            }
            self.drain(session);
        }
    }

    /// Runs one connection until it wants a timeout: sends what it sends, acts on its events.
    fn drain(&mut self, session: VoiceSessionId) {
        let deaf = self.deafened();
        let Media {
            links,
            keys,
            socket,
            local,
            paths,
            turn_server,
            relay,
            events,
            ..
        } = self;
        let out = Out { events };
        let wire = wire(socket, *paths, *turn_server);
        let Some(link) = links.get_mut(&session) else {
            return;
        };
        loop {
            match link.rtc.poll_output() {
                Ok(Output::Timeout(t)) => {
                    link.timeout = t;
                    return;
                }
                Ok(Output::Transmit(t)) => {
                    match relay.as_mut() {
                        Some(r) if r.relayed() == Some(t.source) => {
                            r.send(&wire, t.destination, &t.contents, now());
                        }
                        // Refused by the wire unless a direct path was accepted.
                        _ if t.source == *local => {
                            wire.send(t.destination, &t.contents);
                        }
                        _ => {}
                    }
                }
                Ok(Output::Event(e)) => on_event(link, &session, keys, &out, deaf, e),
                Err(_) => {
                    link.connected = false;
                    link.timeout = now() + IDLE;
                    return;
                }
            }
        }
    }
}

fn on_event(
    link: &mut Link,
    session: &VoiceSessionId,
    keys: &mut StayKeys,
    out: &Out<'_>,
    deaf: bool,
    e: Event,
) {
    match e {
        Event::Connected => {
            link.connected = true;
            out.emit(VoiceEvent::Connected(link.member));
        }
        Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
            link.connected = false;
        }
        Event::MediaAdded(m) if m.kind == MediaKind::Audio => link.mid = Some(m.mid),
        Event::MediaData(d) if !deaf && Some(d.mid) == link.mid => {
            if let Ok(frame) = keys.open(session, &d.data) {
                out.emit(VoiceEvent::Audio {
                    member: link.member,
                    frame,
                });
            }
        }
        _ => {}
    }
}

/// What the application hears about a participant that was skipped.
fn refusal(member: MemberId, e: AddError) -> VoiceEvent {
    match e {
        AddError::Missing => VoiceEvent::Warning(
            "a participant came without a key package or member key; skipped".into(),
        ),
        AddError::Refused(e) => VoiceEvent::Warning(format!(
            "a participant's key package was refused ({e}); skipped"
        )),
        AddError::KeyChanged => VoiceEvent::KeyChanged { member },
        AddError::Unpinned(e) => VoiceEvent::Warning(format!(
            "a participant's key could not be pinned ({e}); skipped"
        )),
    }
}

/// A participant as the application sees it: the key material stays in the session.
fn public(mut p: VoiceParticipant) -> VoiceParticipant {
    p.key_package = None;
    p.member_public_key = None;
    p
}

/// The address of the default route, found without sending anything.
fn default_ip() -> Option<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").ok()?;
    // TEST-NET-1 (RFC 5737): connecting a UDP socket sends nothing.
    probe.connect("192.0.2.1:9").ok()?;
    let ip = probe.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then_some(ip)
}

/// The socket's reader: every datagram goes to the media thread.
fn spawn_reader(
    socket: Arc<UdpSocket>,
    tx: Sender<Input>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    std::thread::Builder::new()
        .name("zaun-voice-net".into())
        .spawn(move || {
            let mut buf = vec![0u8; 2048];
            while !stop.load(Ordering::Relaxed) {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        let data = buf[..n].to_vec();
                        if tx.send(Input::Udp { from, data }).is_err() {
                            return;
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => return,
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_key_is_reported_with_its_member_and_nothing_else_names_one() {
        let member = MemberId::from_bytes([2; 16]);
        assert!(matches!(
            refusal(member, AddError::KeyChanged),
            VoiceEvent::KeyChanged { member: m } if m == member
        ));
        for e in [
            AddError::Missing,
            AddError::Refused(zaun_community_protocol::crypto::voice::VoiceError::Replay),
            AddError::Unpinned("disk full".into()),
        ] {
            assert!(matches!(refusal(member, e), VoiceEvent::Warning(_)));
        }
    }
}
