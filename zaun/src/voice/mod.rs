//! Voice channels (specification §8.12, ADR-0018): join, leave, mute, moderate, and an
//! end-to-end encrypted mesh of WebRTC connections, one per other participant.
//!
//! The host relays signalling and keys and never sees media. Every frame is sealed with
//! SFrame under a key that only reaches the other participants inside X-Wing (post-quantum
//! hybrid) wrappings, signed with this member's key; WebRTC's own DTLS-SRTP runs underneath.
//!
//! Media is relayed by default: the stay takes an allocation on the host's TURN server and
//! offers only that relayed address, so other participants never learn this device's IP
//! address. A direct (peer-to-peer) path is an option the application turns on
//! ([`VoiceOptions::allow_direct`]); a host without a TURN server offers nothing else.
//!
//! The application brings the sound: it encodes Opus frames (20 ms, 48 kHz) and hands them
//! to [`VoiceSession::send_audio`], and plays the frames [`VoiceEvent::Audio`] delivers. It
//! encodes at the channel's bitrate, which a channel manager sets
//! ([`Channel::set_bitrate`](crate::Channel::set_bitrate)): [`VoiceSession::bitrate`] at
//! first, and each [`VoiceEvent::BitrateChanged`] after. An [`AudioPlayer`] fed through
//! ffmpeg takes it from [`VoiceSession::ffmpeg_options`].
//!
//! ```no_run
//! # use zaun_client::{Community, VoiceEvent};
//! # fn opus_frame() -> Vec<u8> { Vec::new() }
//! # fn play(_: &[u8]) {}
//! # fn demo(community: &Community) -> zaun_client::Result<()> {
//! let lounge = community.channel_by_name("lounge").expect("a voice channel");
//! let voice = lounge.join()?;
//! voice.send_audio(&opus_frame());
//! while let Some(event) = voice.next_event(std::time::Duration::from_millis(20)) {
//!     if let VoiceEvent::Audio { frame, .. } = event {
//!         play(&frame);
//!     }
//! }
//! voice.leave()?;
//! # Ok(()) }
//! ```

pub(crate) mod consent;
mod keys;
mod media;
mod ogg;
mod pinning;
mod player;
mod policy;
mod relay;
mod signal;
mod stay;
pub(crate) mod video;
mod worker;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use zaun_community_protocol::command::object::{IcePolicy, Opaque};
use zaun_community_protocol::command::voice::{Join, Joined, Leave, Moderate, Update};
use zaun_community_protocol::event::Event as Catalogue;
use zaun_community_protocol::ids::{ChannelId, CommunityId, VoiceSessionId};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::store::Store;

use keys::StayKeys;
use media::Input;
use video::VideoKind;

pub use player::{AudioPlayer, AudioPlayerEvent, AudioPlayerStatus, AudioResource, FfmpegOptions};

/// Events a voice session keeps for an application that reads slowly; past this, audio is
/// dropped first (it is stale anyway).
const EVENT_QUEUE: usize = 512;

/// The voice sessions' inputs, by community, shared with the driver, which hands them the
/// host's voice events.
pub(crate) type Routes = Arc<Mutex<BTreeMap<CommunityId, Sender<Input>>>>;

/// Gives a voice event, or a voice channel's `channel.updated` (its bitrate), to the
/// community's session. Returns whether the event is the session's alone (`voice.signal`,
/// `voice.keys`, `voice.keys.request`), so the application does not see it.
pub(crate) fn route(routes: &Routes, community: CommunityId, event: &Catalogue) -> bool {
    let input = match event {
        Catalogue::VoiceJoined(j) => Input::Joined(j.participant.clone()),
        Catalogue::VoiceUpdated(u) => Input::Updated(u.participant.clone()),
        Catalogue::VoiceLeft(l) => Input::Left(*l),
        Catalogue::VoiceSignal(s) => Input::Signal(s.clone()),
        Catalogue::VoiceKeys(k) => Input::Keys(k.clone()),
        Catalogue::VoiceKeysRequest(r) => Input::KeysRequest(*r),
        Catalogue::ChannelUpdated(c) => match c.bitrate {
            Some(bps) => Input::Bitrate(c.channel_id, bps),
            None => return false,
        },
        _ => return false,
    };
    let private = matches!(
        input,
        Input::Signal(_) | Input::Keys(_) | Input::KeysRequest(_)
    );
    let map = routes.lock().unwrap_or_else(PoisonError::into_inner);
    match map.get(&community) {
        Some(tx) => {
            let _ = tx.send(input);
            private
        }
        None => false,
    }
}

/// Ends the community's voice session: its host connection is gone or the member was removed.
pub(crate) fn end(routes: &Routes, community: CommunityId) {
    let tx = routes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&community);
    if let Some(tx) = tx {
        let _ = tx.send(Input::HostGone);
    }
}

/// How a voice session connects.
///
/// By default media goes through the host's TURN relay, and peers see only the relay's
/// address. The relay sees this device's address and the encrypted frames. The relay is
/// reached as the host lists it: `turn:` over UDP or TCP, or `turns:` over TLS 1.3 with the
/// post-quantum X25519MLKEM768 key exchange (a relay without it is refused).
#[derive(Debug, Clone, Default)]
pub struct VoiceOptions {
    /// Also offer peers a direct path to this device's own address, when the host allows it
    /// (`ice_policy` `all` or `direct`). The other participants then learn this device's IP
    /// address, so ask the user first. Off by default: media is relayed, and a join to a host
    /// without a relay is refused.
    pub allow_direct: bool,
    /// The address the stay's socket binds to; `None` takes the address that reaches the
    /// TURN server (or, without one, the default route). It is offered to peers only with
    /// [`allow_direct`](Self::allow_direct).
    pub host_ip: Option<IpAddr>,
    /// Join muted.
    pub self_mute: bool,
    /// Join deafened: incoming audio is dropped, peers wrap this stay none of their keys, and
    /// keys that reach it anyway are not installed.
    pub self_deaf: bool,
    /// Carry camera and screen video (VP8): offer and take the video m-lines, send what
    /// [`VoiceSession::send_video`] is given, and deliver [`VoiceEvent::Video`]. Off by
    /// default: the stay is audio only, and browsers send it no video.
    pub video: bool,
    /// Certificate authorities (DER) to trust for `turns:` relays besides the Mozilla roots,
    /// for a host whose relay has a certificate from a private authority.
    pub turn_tls_roots: Vec<Vec<u8>>,
    /// The most revealing `ice_policy` the user agreed to join under on this host
    /// (specification §8.12, "Consent"): ask with [`consent_text`](crate::consent_text) and
    /// remember the answer per host. A host whose policy reveals more is refused with
    /// [`Error::VoiceConsent`] before `voice.join` is sent (the welcome names the host's
    /// policy, `CommunityData::voice_policy`). `None` (the default): every join on a host
    /// with voice is refused so, naming its policy.
    pub consent: Option<IcePolicy>,
}

pub use stay::VoiceEvent;

/// One stay in a voice channel. Dropping it leaves the channel.
pub struct VoiceSession {
    community: CommunityId,
    channel: ChannelId,
    session: VoiceSessionId,
    input: Sender<Input>,
    events: Receiver<VoiceEvent>,
    can_send: Arc<AtomicBool>,
    /// Frames that arrived from a participant and did not open.
    refused: Arc<AtomicU64>,
    /// The channel's Opus bitrate, as the host last said.
    bitrate: Arc<AtomicU32>,
    client: Client,
    threads: Vec<JoinHandle<()>>,
    left: bool,
}

impl VoiceSession {
    /// The community.
    #[must_use]
    pub const fn community(&self) -> CommunityId {
        self.community
    }

    /// The voice channel.
    #[must_use]
    pub const fn channel(&self) -> ChannelId {
        self.channel
    }

    /// This stay's voice session, as the host named it.
    #[must_use]
    pub const fn voice_session(&self) -> VoiceSessionId {
        self.session
    }

    /// The channel's Opus bitrate in bits per second (specification §8.12): encode the frames
    /// given to [`send_audio`](Self::send_audio) at it. It is what `voice.join` said, then
    /// each change a channel manager makes ([`VoiceEvent::BitrateChanged`]).
    #[must_use]
    pub fn bitrate(&self) -> u32 {
        self.bitrate.load(Ordering::Relaxed)
    }

    /// [`FfmpegOptions`] that transcode at the channel's [`bitrate`](Self::bitrate) now, for
    /// what an [`AudioPlayer`] subscribed here plays. A resource keeps the bitrate it was made
    /// with; one made after a [`VoiceEvent::BitrateChanged`] takes the new one.
    #[must_use]
    pub fn ffmpeg_options(&self) -> FfmpegOptions {
        FfmpegOptions {
            bitrate_kbps: self.bitrate().div_ceil(1_000),
            ..FfmpegOptions::default()
        }
    }

    /// Sends one Opus packet to every connected participant, sealed, now: the caller keeps
    /// the time (one packet per 20 ms for 20 ms packets). Its duration comes from its TOC
    /// byte. Frames are dropped while this member is muted (by itself or a moderator) or may
    /// not speak. To play files or streams in real time, [`subscribe`](Self::subscribe) to an
    /// [`AudioPlayer`] instead.
    pub fn send_audio(&self, frame: &[u8]) {
        if self.can_send.load(Ordering::Relaxed) {
            let samples = ogg::packet_samples(frame).unwrap_or(960);
            let _ = self.input.send(Input::Audio {
                frame: frame.to_vec(),
                samples,
            });
        }
    }

    /// Sends what `player` plays, instead of
    /// any player subscribed before. The player does not keep this session alive.
    pub fn subscribe(&self, player: &AudioPlayer) {
        player.subscribe(player::Sink {
            session: self.session,
            input: self.input.clone(),
            can_send: Arc::clone(&self.can_send),
        });
    }

    /// Stops sending what `player` plays.
    pub fn unsubscribe(&self, player: &AudioPlayer) {
        player.unsubscribe(self.session);
    }

    /// How many frames arrived from participants and did not open (a wrong key, a damaged
    /// frame, one that was never sealed, or one sealed under an epoch this stay never had or
    /// no longer keeps, around joins and leaves); none are played.
    #[must_use]
    pub fn frames_refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Whether frames given to [`send_audio`](Self::send_audio) are sent now.
    #[must_use]
    pub fn can_send(&self) -> bool {
        self.can_send.load(Ordering::Relaxed)
    }

    /// The next event, or `None` when none arrives within `timeout` or the session ended.
    #[must_use]
    pub fn next_event(&self, timeout: Duration) -> Option<VoiceEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    /// The events, blocking; ends with the session.
    pub fn events(&self) -> impl Iterator<Item = VoiceEvent> + Send + 'static {
        self.events.clone().into_iter()
    }

    /// Mutes or deafens this member (`voice.update`); deafened, incoming audio is dropped.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn set_self(&self, mute: Option<bool>, deaf: Option<bool>) -> Result<()> {
        let body = Update {
            self_mute: mute,
            self_deaf: deaf,
            ..Update::default()
        };
        // Undeafened before the host hears it: peers rekey for this stay once it announces
        // the change, and keys that came while the stay was still deafened would be dropped.
        // (Refused, the host still lists it deafened, so no peer wraps it anything.)
        if deaf == Some(false) {
            let _ = self.input.send(Input::SetSelf {
                mute: None,
                deaf: Some(false),
            });
        }
        self.client.command(self.community, None, body)?;
        let _ = self.input.send(Input::SetSelf { mute, deaf });
        Ok(())
    }

    /// Says whether this member sends camera video (`video`) and shares a screen (`stream`)
    /// (`voice.update`; `None` leaves one as it is): everyone in the channel sees them in
    /// [`VoiceParticipant`](zaun_community_protocol::command::object::VoiceParticipant), and
    /// turning one on needs `STREAM` in the channel. Frames given to
    /// [`send_video`](Self::send_video) go out only while their flag is on, so turn it on
    /// first, and off once the frames stopped.
    ///
    /// # Errors
    /// The host refused (no `STREAM`) or did not answer; the flags are as they were.
    pub fn set_media(&self, video: Option<bool>, stream: Option<bool>) -> Result<()> {
        // Off at once: nothing more of it is sealed, even before the host hears.
        for (kind, on) in [(VideoKind::Camera, video), (VideoKind::Screen, stream)] {
            if on == Some(false) {
                let _ = self.input.send(Input::SetVideo { kind, on: false });
            }
        }
        let body = Update {
            self_video: video,
            self_stream: stream,
            ..Update::default()
        };
        self.client.command(self.community, None, body)?;
        for (kind, on) in [(VideoKind::Camera, video), (VideoKind::Screen, stream)] {
            if let Some(on) = on {
                let _ = self.input.send(Input::SetVideo { kind, on });
            }
        }
        Ok(())
    }

    /// Sends one encoded VP8 frame of this member's `kind` video to every participant whose
    /// connection takes video ([`VoiceOptions::video`] on both sides), sealed, now; the caller
    /// keeps the time. Dropped while that flag is off ([`set_media`](Self::set_media)); mute
    /// does not apply. Answer [`VoiceEvent::KeyframeWanted`] with a key frame.
    pub fn send_video(&self, kind: VideoKind, frame: &[u8]) {
        let _ = self.input.send(Input::Video {
            kind,
            frame: frame.to_vec(),
        });
    }

    /// Leaves the channel (`voice.leave`) and closes every media connection.
    ///
    /// # Errors
    /// The host refused or did not answer; the media is closed either way.
    pub fn leave(mut self) -> Result<()> {
        self.left = true;
        self.stop();
        self.client
            .command(self.community, None, Leave {})
            .map(|_| ())
    }

    fn stop(&mut self) {
        let routes = self.client.voice_routes();
        let mut map = routes.lock().unwrap_or_else(PoisonError::into_inner);
        if map
            .get(&self.community)
            .is_some_and(|tx| tx.same_channel(&self.input))
        {
            map.remove(&self.community);
        }
        drop(map);
        let _ = self.input.send(Input::Stop);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for VoiceSession {
    fn drop(&mut self) {
        if !self.left {
            self.stop();
            // Best effort: the host also ends the stay when this connection closes.
            let (client, community) = (self.client.clone(), self.community);
            let _ = std::thread::Builder::new()
                .name("zaun-voice-leave".into())
                .spawn(move || {
                    let _ = client.command(community, None, Leave {});
                });
        }
    }
}

impl Client {
    /// Joins voice channel `channel` (`voice.join`) and connects to everyone in it. The media
    /// is end-to-end encrypted (ADR-0018) and relayed through the host's TURN server; see
    /// [`VoiceOptions`] for when a direct connection, which shows this device's IP address to
    /// the other participants, is used. With a relay, this returns once the allocation is up
    /// (a few round trips; at most about 8 s).
    ///
    /// # Errors
    /// [`Error::UnknownCommunity`]; [`Error::Voice`] when already in voice in this community,
    /// the host's media policy is not acceptable, or its TURN relay cannot be used (then this
    /// client leaves again); the host's refusal (no `CONNECT`, full, timed out).
    pub(crate) fn join_voice(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: VoiceOptions,
    ) -> Result<VoiceSession> {
        let me = self
            .data(&community)
            .map(|c| c.me)
            .ok_or(Error::UnknownCommunity)?;
        let member_key = Store::new(&self.inner_dir()).load_key(&community, "member.key")?;
        let pins = Box::new(pinning::HostPins::new(self.clone(), community));
        let keys = StayKeys::new(member_key, community, channel, me, self.now_ms(), pins)
            .map_err(|e| Error::Voice(format!("voice keys: {e}")))?;
        let (input, inbox) = unbounded();
        {
            let routes = self.voice_routes();
            let mut map = routes.lock().unwrap_or_else(PoisonError::into_inner);
            if map.contains_key(&community) {
                return Err(Error::Voice(
                    "already in a voice channel of this community; leave it first".into(),
                ));
            }
            map.insert(community, input.clone());
        }
        let unroute = || {
            self.voice_routes()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&community);
        };
        // The welcome named the host's policy: the user is asked before the host hears of the
        // join. Without one (voice is off there) the host refuses the join.
        let known = self.data(&community).and_then(|c| c.voice_policy);
        if let Some(policy) = known
            && !consent::consented(policy, options.consent)
        {
            unroute();
            return Err(Error::VoiceConsent(policy));
        }
        let body = Join {
            channel_id: Some(channel),
            key_package: Opaque(keys.key_package()),
            self_mute: options.self_mute,
            self_deaf: options.self_deaf,
        };
        let joined: Joined = match self.command(community, Some(channel), body) {
            Ok(j) => j,
            Err(e) => {
                unroute();
                return Err(e);
            }
        };
        let leave = || {
            unroute();
            let _ = self.command(community, None, Leave {});
        };
        // The policy changed since the welcome: nothing has reached a relay or a peer yet.
        if !consent::consented(joined.ice_policy, options.consent) {
            leave();
            return Err(Error::VoiceConsent(joined.ice_policy));
        }
        let refuse = |text: &str| {
            leave();
            Err(Error::Voice(text.into()))
        };
        let mut paths = match policy::decide(joined.ice_policy, options.allow_direct) {
            Ok(p) => p,
            Err(refusal) => return refuse(refusal.text()),
        };
        let mut notice = None;
        let turn = if paths.relay {
            match relay::servers(&joined.ice_servers) {
                Ok(servers) => servers,
                // The application accepted a direct path, and the host allows one.
                Err(why) if paths.host => {
                    paths = policy::Paths::DIRECT;
                    notice = Some(format!("{}; using the direct path only", why.text()));
                    Vec::new()
                }
                Err(why) => return refuse(why.text()),
            }
        } else {
            Vec::new()
        };
        let tls = if turn.iter().any(|s| matches!(s.leg, relay::Leg::Tls(_))) {
            match relay::tls_config(&options.turn_tls_roots) {
                Ok(config) => Some(config),
                Err(text) => return refuse(&text),
            }
        } else {
            None
        };
        let (out, events) = bounded(EVENT_QUEUE);
        let (cmds, cmd_rx) = unbounded();
        let can_send = Arc::new(AtomicBool::new(false));
        let (ready, started) = bounded(1);
        let refused = Arc::new(AtomicU64::new(0));
        let bitrate = Arc::new(AtomicU32::new(joined.bitrate));
        let start = media::Start {
            refused: Arc::clone(&refused),
            bitrate: Arc::clone(&bitrate),
            me,
            joined: joined.clone(),
            keys,
            paths,
            turn,
            tls,
            notice,
            host_ip: options.host_ip,
            self_mute: options.self_mute,
            self_deaf: options.self_deaf,
            video: options.video,
            wall: {
                let c = self.clone();
                Box::new(move || c.now_ms())
            },
        };
        let threads = match media::spawn(
            start,
            input.clone(),
            inbox,
            out.clone(),
            cmds,
            Arc::clone(&can_send),
            ready,
        ) {
            Ok(mut t) => {
                match worker::spawn(self.clone(), community, cmd_rx, out) {
                    Ok(w) => t.push(w),
                    Err(e) => {
                        unroute();
                        let _ = input.send(Input::Stop);
                        let _ = self.command(community, None, Leave {});
                        return Err(Error::Voice(format!("thread: {e}")));
                    }
                }
                t
            }
            Err(e) => {
                unroute();
                let _ = self.command(community, None, Leave {});
                return Err(Error::Voice(e));
            }
        };
        let session = VoiceSession {
            community,
            channel: joined.channel_id,
            session: joined.voice_session,
            input,
            events,
            can_send,
            refused,
            bitrate,
            client: self.clone(),
            threads,
            left: false,
        };
        let wait = media::ALLOCATE_WITHIN + Duration::from_secs(2);
        match started.recv_timeout(wait) {
            Ok(Ok(())) => Ok(session),
            Ok(Err(text)) => {
                let _ = session.leave();
                Err(Error::Voice(text))
            }
            Err(_) => {
                let _ = session.leave();
                Err(Error::Voice("the media thread did not start".into()))
            }
        }
    }

    /// Server-mutes, server-deafens, moves or disconnects a member in voice
    /// (`voice.moderate`; `MUTE_MEMBERS`, `DEAFEN_MEMBERS`, `MOVE_MEMBERS`).
    ///
    /// # Errors
    /// The host refused (missing permission, rank) or did not answer.
    pub fn moderate_voice(&self, community: CommunityId, action: Moderate) -> Result<()> {
        self.command(community, None, action).map(|_| ())
    }
}
