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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input as RtcInput, Output, Rtc, RtcConfig};
use zaun_community_protocol::command::object::{Opaque, VoiceParticipant};
use zaun_community_protocol::command::voice::{Joined, KeysRequest, Signal as SignalBody};
use zaun_community_protocol::event::{VoiceKeys, VoiceKeysRequest, VoiceLeft, VoiceSignal};
use zaun_community_protocol::ids::{ChannelId, MemberId, VoiceSessionId};

use super::VoiceEvent;
use super::keys::StayKeys;
use super::policy::{self, Paths};
use super::relay::{Leg, Relay, RelayNews, TurnServer, Wire};
use super::signal::Signal;
use super::stay::{Act, HostInput, Stay};
use super::video::{self, VideoKind};
use super::worker::Cmd;
/// The longest the thread sleeps without a reason.
const IDLE: Duration = Duration::from_millis(500);
/// How long one TURN server has to give an allocation.
const ALLOCATE_EACH: Duration = Duration::from_secs(4);
/// How long all of them have.
pub(crate) const ALLOCATE_WITHIN: Duration = Duration::from_secs(8);
/// A peer's candidates one connection tries, SDP and trickled together: a browser offers a
/// few per network interface and TURN transport, and each one takes a relay permission and
/// connectivity checks, so a peer cannot make this stay probe without end.
const REMOTE_CANDIDATES_MAX: usize = 16;

/// What the media thread hears.
pub(crate) enum Input {
    Udp {
        from: SocketAddr,
        data: Vec<u8>,
    },
    /// Bytes from the TCP connection to the TURN server `leg` (the allocation attempt).
    Tcp {
        leg: u32,
        data: Vec<u8>,
    },
    /// That connection closed.
    TcpClosed {
        leg: u32,
    },
    Joined(VoiceParticipant),
    Updated(VoiceParticipant),
    Left(VoiceLeft),
    Signal(VoiceSignal),
    Keys(VoiceKeys),
    KeysRequest(VoiceKeysRequest),
    /// A voice channel's bitrate, from its `channel.updated`.
    Bitrate(ChannelId, u32),
    /// One Opus packet and the samples (48 kHz) it holds.
    Audio {
        frame: Vec<u8>,
        samples: u32,
    },
    SetSelf {
        mute: Option<bool>,
        deaf: Option<bool>,
    },
    /// One encoded VP8 frame of this member's `kind` video.
    Video {
        kind: VideoKind,
        frame: Vec<u8>,
    },
    /// The host took this member's `kind` flag.
    SetVideo {
        kind: VideoKind,
        on: bool,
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
    /// Counts frames that arrived and did not open.
    pub(crate) refused: Arc<AtomicU64>,
    /// The channel's Opus bitrate, kept for the session as the host changes it.
    pub(crate) bitrate: Arc<AtomicU32>,
    pub(crate) me: MemberId,
    pub(crate) joined: Joined,
    pub(crate) keys: StayKeys,
    pub(crate) paths: Paths,
    /// The TURN servers to try in order, when `paths.relay`.
    pub(crate) turn: Vec<TurnServer>,
    /// The TLS configuration for `turns:` servers, when one is listed.
    pub(crate) tls: Option<Arc<rustls::ClientConfig>>,
    /// Said to the application once the stay begins (a relay this client cannot use).
    pub(crate) notice: Option<String>,
    pub(crate) host_ip: Option<IpAddr>,
    pub(crate) self_mute: bool,
    pub(crate) self_deaf: bool,
    /// Offer and take camera and screen m-lines ([`super::VoiceOptions::video`]).
    pub(crate) video: bool,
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
    /// The camera's and the screen's mids, once negotiated.
    video_mids: Vec<(Mid, VideoKind)>,
    /// Both sides said video: this member's video goes on it.
    video: bool,
    pending: Option<SdpPendingOffer>,
    connected: bool,
    timeout: Instant,
    /// The peer's candidates tried so far (at most [`REMOTE_CANDIDATES_MAX`]).
    remote: usize,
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
    /// The roster, keys and rules; this thread is its transport.
    stay: Stay,
    paths: Paths,
    socket: Arc<UdpSocket>,
    local: SocketAddr,
    turn: Vec<TurnServer>,
    tls: Option<Arc<rustls::ClientConfig>>,
    /// The TURN server the stay talks to over UDP, once one was chosen.
    turn_server: Option<SocketAddr>,
    /// The allocation attempt whose TCP connection is current; others' bytes are stale.
    tcp_leg: u32,
    /// Where the TCP reader hands what it reads.
    inputs: Sender<Input>,
    relay: Option<Relay>,
    relay_lost: bool,
    /// The TURN client's clock starts here.
    base: Instant,
    links: BTreeMap<VoiceSessionId, Link>,
    refused: Arc<AtomicU64>,
    bitrate: Arc<AtomicU32>,
    rtp: u64,
    /// Camera and screen m-lines are offered and taken.
    video: bool,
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
    let inputs = tx.clone();
    let reader = spawn_reader(Arc::clone(&socket), tx, Arc::clone(&stop))
        .map_err(|e| format!("thread: {e}"))?;
    let turn = start
        .turn
        .into_iter()
        .filter(|s| s.addr.is_ipv4() == local.is_ipv4())
        .collect();
    let stay = Stay::new(
        start.me,
        &start.joined,
        start.keys,
        start.self_mute,
        start.self_deaf,
        false,
    );
    let mut media = Media {
        stay,
        paths: start.paths,
        socket,
        local,
        turn,
        tls: start.tls,
        turn_server: None,
        tcp_leg: 0,
        inputs,
        relay: None,
        relay_lost: false,
        base: now(),
        links: BTreeMap::new(),
        refused: start.refused,
        bitrate: start.bitrate,
        rtp: 0,
        video: start.video,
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
        let mut why = None;
        for server in &servers {
            self.tcp_leg += 1;
            let (mut relay, reader) =
                match Relay::allocate(self.local, server, self.base, self.tls.as_ref()) {
                    Ok(r) => r,
                    Err(text) => {
                        why = Some(text);
                        continue;
                    }
                };
            self.turn_server = (server.leg == Leg::Udp).then_some(server.addr);
            if let Some(stream) = reader
                && spawn_tcp_reader(stream, self.inputs.clone(), self.tcp_leg).is_err()
            {
                why = Some("the TCP connection to the host's TURN relay could not be read");
                continue;
            }
            let give_up = (now() + ALLOCATE_EACH).min(all_by);
            loop {
                let t = now();
                let news = relay.drive(&wire(&self.socket, self.paths, self.turn_server), t);
                if news.iter().any(|n| matches!(n, RelayNews::Allocated(_))) {
                    self.relay = Some(relay);
                    return Ok(());
                }
                if news.contains(&RelayNews::Failed) || t >= give_up {
                    why = relay.failure().or(why);
                    break;
                }
                let wake = relay.wake().unwrap_or(t + IDLE).min(give_up);
                match rx.recv_timeout(wake.saturating_duration_since(t)) {
                    Ok(Input::Udp { from, data }) if Some(from) == self.turn_server => {
                        let _ = relay.recv(from, self.local, &data, now());
                    }
                    Ok(Input::Tcp { leg, data }) if leg == self.tcp_leg => {
                        let _ = relay.recv_tcp(&data, now());
                    }
                    Ok(Input::TcpClosed { leg }) if leg == self.tcp_leg => {
                        why = Some(
                            relay
                                .failure()
                                .unwrap_or("the host's TURN relay closed the TCP connection"),
                        );
                        break;
                    }
                    // Nothing else may reach a stay that has not offered anything yet.
                    Ok(Input::Udp { .. } | Input::Tcp { .. } | Input::TcpClosed { .. })
                    | Err(RecvTimeoutError::Timeout) => {}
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
            why.unwrap_or(
                "the host's TURN relay gave no allocation (unreachable, or it refused the \
                 credentials)",
            )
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
        self.can_send.store(self.stay.can_send(), Ordering::Relaxed);
    }

    fn wall(&self) -> u64 {
        (self.wall)()
    }

    /// The participants already in the channel: verify each and offer it a connection.
    fn begin(&mut self, joined: &Joined) {
        self.update_can_send();
        let acts = self.stay.begin(joined, self.wall());
        self.act(acts);
    }

    /// Carries out what the stay decided; `false` once the stay is over.
    fn act(&mut self, acts: Vec<Act>) -> bool {
        for a in acts {
            match a {
                Act::Open {
                    session,
                    member,
                    offer,
                } => {
                    let link = Link {
                        member,
                        rtc: self.new_rtc(),
                        mid: None,
                        video_mids: Vec::new(),
                        video: false,
                        pending: None,
                        connected: false,
                        timeout: now(),
                        remote: 0,
                    };
                    self.links.insert(session, link);
                    if offer {
                        self.offer(session);
                    }
                }
                Act::Close(session) => {
                    if let Some(mut link) = self.links.remove(&session) {
                        link.rtc.disconnect();
                    }
                }
                Act::Signal(session, signal) => self.on_signal(session, signal),
                Act::Tell {
                    session,
                    member,
                    signal,
                } => self.send_signal(member, session, &signal),
                Act::Keys(body) => {
                    let _ = self.cmds.send(Cmd::Keys(body));
                }
                Act::RequestKeys(to) => {
                    let _ = self.cmds.send(Cmd::KeysRequest(KeysRequest { to }));
                }
                Act::VideoEnded { member, kind, .. } => {
                    self.emit(VoiceEvent::VideoEnded { member, kind });
                }
                // The stay seals no more of it; the application hears `Updated`.
                Act::StopVideo(_) => {}
                // The application encodes (this side only seals and sends what it is given):
                // it reads the new bitrate from the session and hears `BitrateChanged`.
                Act::Bitrate(bps) => self.bitrate.store(bps, Ordering::Relaxed),
                Act::Event(e) => self.emit(e),
                Act::End(e) => {
                    self.emit(e);
                    return false;
                }
            }
        }
        self.update_can_send();
        true
    }

    fn new_rtc(&self) -> Rtc {
        let mut rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_vp8(self.video)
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

    /// Seals `s` for `session`'s peer and has the worker send it.
    fn send_signal(&mut self, to: MemberId, session: VoiceSessionId, s: &Signal) {
        let data = match self.stay.seal_signal(&session, s) {
            Ok(data) => data,
            Err(why) => return self.emit(VoiceEvent::Warning(why)),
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
        // Camera then screen, after the audio: the order names them (specification §8.12).
        let video_mids: Vec<(Mid, VideoKind)> = if self.video {
            VideoKind::ALL
                .iter()
                .map(|k| {
                    let m =
                        change.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
                    (m, *k)
                })
                .collect()
        } else {
            Vec::new()
        };
        let Some((offer, pending)) = change.apply() else {
            return;
        };
        link.mid = Some(mid);
        link.video_mids = video_mids;
        link.pending = Some(pending);
        let sdp = policy::filter_sdp(paths, &offer.to_sdp_string());
        let member = link.member;
        let video = self.video;
        self.drain(session);
        self.send_signal(member, session, &Signal::Offer { sdp, video });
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
            let activate = (self.stay.next_deadline())
                .map(|at| t + Duration::from_millis(at.saturating_sub(self.wall())));
            let deadline = self
                .links
                .values()
                .map(|l| l.timeout)
                .chain(activate)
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
        let host = match input {
            Input::Stop => return false,
            Input::Udp { from, data } => {
                self.on_udp(from, &data);
                return true;
            }
            Input::Tcp { leg, data } => {
                if leg == self.tcp_leg {
                    self.on_tcp(&data);
                }
                return true;
            }
            Input::TcpClosed { leg } => {
                if leg == self.tcp_leg && self.relay.is_some() {
                    self.relay_lost = true;
                }
                return true;
            }
            Input::Audio { frame, samples } => {
                self.send_frame(&frame, samples);
                return true;
            }
            Input::Video { kind, frame } => {
                self.send_video(kind, &frame);
                return true;
            }
            Input::SetVideo { kind, on } => {
                self.stay.set_video(kind, on);
                return true;
            }
            Input::SetSelf { mute, deaf } => {
                self.stay.set_self(mute, deaf);
                self.update_can_send();
                return true;
            }
            Input::HostGone => HostInput::Gone,
            Input::Joined(p) => HostInput::Joined(p),
            Input::Updated(p) => HostInput::Updated(p),
            Input::Left(l) => HostInput::Left(l),
            Input::Signal(s) => HostInput::Signal(s),
            Input::Keys(k) => HostInput::Keys(k),
            Input::KeysRequest(r) => HostInput::KeysRequest(r),
            Input::Bitrate(channel, bps) => HostInput::Bitrate(channel, bps),
        };
        let acts = self.stay.on_host(host, self.wall());
        self.act(acts)
    }

    fn on_signal(&mut self, session: VoiceSessionId, signal: Signal) {
        let paths = self.paths;
        let Some(link) = self.links.get_mut(&session) else {
            return;
        };
        // A peer's candidates are its own choice: this stay tries only so many, and the
        // relay needs a permission for each.
        let room = REMOTE_CANDIDATES_MAX.saturating_sub(link.remote);
        let (signal, theirs) = match signal {
            Signal::Offer { sdp, video } => {
                let (sdp, theirs) = policy::remote_sdp(&sdp, None, room);
                (Signal::Offer { sdp, video }, theirs)
            }
            Signal::Answer { sdp, video } => {
                let (sdp, theirs) = policy::remote_sdp(&sdp, None, room);
                (Signal::Answer { sdp, video }, theirs)
            }
            Signal::Candidate { c } => match policy::remote_candidate(&c, None, room) {
                Some(cand) => (Signal::Candidate { c }, vec![cand]),
                None => return,
            },
            // The stay's own; never handed to a connection.
            Signal::Keyed { .. } => return,
        };
        link.remote += theirs.len();
        self.permit(&theirs);
        let Some(link) = self.links.get_mut(&session) else {
            return;
        };
        let member = link.member;
        let take_video = self.video;
        let reply = match signal {
            Signal::Offer { sdp, video } => {
                // Video only from a peer that said so; with VP8 off, str0m rejects the m-lines.
                let mids = video::video_mids(&sdp);
                link.video = take_video && video && mids.len() == VideoKind::ALL.len();
                if link.video {
                    link.video_mids = mids
                        .iter()
                        .zip(VideoKind::ALL)
                        .map(|(m, k)| (Mid::from(m.as_str()), k))
                        .collect();
                }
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
                        video: link.video,
                    }),
                    Err(e) => {
                        self.emit(VoiceEvent::Warning(format!("an offer was refused: {e}")));
                        return;
                    }
                }
            }
            Signal::Answer { sdp, video } => {
                let Some(pending) = link.pending.take() else {
                    return;
                };
                // An older client or a bot answers without video, and is sent none.
                link.video = video && !link.video_mids.is_empty();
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
            Signal::Keyed { .. } => None,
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

    /// Bytes from the TURN server's TCP connection: the peers' datagrams it relayed.
    fn on_tcp(&mut self, data: &[u8]) {
        let Some(relay) = self.relay.as_mut() else {
            return;
        };
        let Some(relayed) = relay.relayed() else {
            return;
        };
        for (peer, bytes) in relay.recv_tcp(data, now()) {
            self.feed(peer, relayed, &bytes);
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
        let wall = self.wall();
        let acts = self.stay.on_time(wall);
        self.act(acts);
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
        let Some(sealed) = self.stay.seal(frame) else {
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
            .filter(|(s, l)| l.connected && l.mid.is_some() && self.stay.sends_to(s))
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

    /// Seals one VP8 frame of this member's `kind` video for each peer that takes video and
    /// hears, and sends it. The stay gives nothing while the flag is off.
    fn send_video(&mut self, kind: VideoKind, frame: &[u8]) {
        let Some(sealed) = self.stay.seal_video(kind, frame) else {
            return;
        };
        let t = now();
        let elapsed = t.saturating_duration_since(self.base);
        let ticks = u64::try_from(elapsed.as_micros() * 9 / 100).unwrap_or(u64::MAX);
        let time = MediaTime::new(ticks, Frequency::NINETY_KHZ);
        let sealed: Arc<[u8]> = sealed.into();
        let sessions: Vec<VoiceSessionId> = self
            .links
            .iter()
            .filter(|(s, l)| l.connected && l.video && self.stay.sends_to(s))
            .map(|(s, _)| *s)
            .collect();
        for session in sessions {
            if let Some(link) = self.links.get_mut(&session)
                && let Some((mid, _)) = link.video_mids.iter().find(|(_, k)| *k == kind)
                && let Some(writer) = link.rtc.writer(*mid)
            {
                let pt = writer
                    .payload_params()
                    .find(|p| p.spec().codec == Codec::Vp8)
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
        let wall = self.wall();
        let Media {
            links,
            stay,
            refused,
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
                Ok(Output::Event(e)) => {
                    on_event(link, &session, stay, refused, &out, e, wall);
                }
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
    stay: &mut Stay,
    refused: &AtomicU64,
    out: &Out<'_>,
    e: Event,
    wall: u64,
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
        // A peer's camera or screen frame: opened only while its flag is on, and only on a
        // connection where both sides said video.
        Event::MediaData(d)
            if link.video
                && !d.data.is_empty()
                && link.video_mids.iter().any(|(m, _)| *m == d.mid) =>
        {
            let Some(&(_, kind)) = link.video_mids.iter().find(|(m, _)| *m == d.mid) else {
                return;
            };
            if !stay.shows(session, kind) {
                return;
            }
            match stay.open_video(session, kind, &d.data, wall) {
                Some((member, frame)) => out.emit(VoiceEvent::Video {
                    member,
                    kind,
                    frame,
                }),
                None => {
                    refused.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        // A peer cannot decode this member's video until a key frame.
        Event::KeyframeRequest(r) if link.video => {
            if let Some(&(_, kind)) = link.video_mids.iter().find(|(m, _)| *m == r.mid) {
                out.emit(VoiceEvent::KeyframeWanted { kind });
            }
        }
        // An empty payload (a sender's padding, bandwidth probes) carries nothing to open, and
        // a peer that is not played (deafened here, or server-muted or without SPEAK there)
        // is dropped before decrypting, uncounted.
        Event::MediaData(d)
            if Some(d.mid) == link.mid && stay.plays(session) && !d.data.is_empty() =>
        {
            match stay.open(session, &d.data, wall) {
                Some((member, frame)) => out.emit(VoiceEvent::Audio { member, frame }),
                None => {
                    refused.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        _ => {}
    }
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
/// Reads the TCP connection to a TURN server until it closes; `leg` names the attempt.
fn spawn_tcp_reader(
    mut stream: std::net::TcpStream,
    tx: Sender<Input>,
    leg: u32,
) -> std::io::Result<JoinHandle<()>> {
    use std::io::Read;
    std::thread::Builder::new()
        .name("zaun-voice-turn".into())
        .spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(Input::TcpClosed { leg });
                        return;
                    }
                    Ok(n) => {
                        let data = buf[..n].to_vec();
                        if tx.send(Input::Tcp { leg, data }).is_err() {
                            return;
                        }
                    }
                }
            }
        })
}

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
