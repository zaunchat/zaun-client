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
//! to [`VoiceSession::send_audio`], and plays the frames [`VoiceEvent::Audio`] delivers.
//!
//! ```no_run
//! # use zaun_client::{Client, VoiceOptions, VoiceEvent};
//! # fn opus_frame() -> Vec<u8> { Vec::new() }
//! # fn play(_: &[u8]) {}
//! # fn demo(zaun: &Client, c: zaun_client::protocol::ids::CommunityId,
//! #         lounge: zaun_client::protocol::ids::ChannelId) -> zaun_client::Result<()> {
//! let voice = zaun.join_voice(c, lounge, VoiceOptions::default())?;
//! voice.send_audio(&opus_frame());
//! while let Some(event) = voice.next_event(std::time::Duration::from_millis(20)) {
//!     if let VoiceEvent::Audio { frame, .. } = event {
//!         play(&frame);
//!     }
//! }
//! voice.leave()?;
//! # Ok(()) }
//! ```

mod channel;
mod keys;
mod media;
mod ogg;
mod pinning;
mod player;
mod policy;
mod relay;
mod signal;
mod worker;

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use zaun_community_protocol::command::object::{Opaque, VoiceParticipant};
use zaun_community_protocol::command::voice::{Join, Joined, Leave, Moderate, Update};
use zaun_community_protocol::event::{Event as Catalogue, VoiceLeftReason};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, VoiceSessionId};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::store::Store;

use keys::StayKeys;
use media::Input;

pub use channel::VoiceChannel;
pub use player::{AudioPlayer, AudioPlayerEvent, AudioPlayerStatus, AudioResource, FfmpegOptions};

/// Events a voice session keeps for an application that reads slowly; past this, audio is
/// dropped first (it is stale anyway).
const EVENT_QUEUE: usize = 512;

/// The voice sessions' inputs, by community, shared with the driver, which hands them the
/// host's voice events.
pub(crate) type Routes = Arc<Mutex<BTreeMap<CommunityId, Sender<Input>>>>;

/// Gives a voice event to the community's session. Returns whether the event is the session's
/// alone (`voice.signal`, `voice.keys`), so the application does not see it.
pub(crate) fn route(routes: &Routes, community: CommunityId, event: &Catalogue) -> bool {
    let input = match event {
        Catalogue::VoiceJoined(j) => Input::Joined(j.participant.clone()),
        Catalogue::VoiceUpdated(u) => Input::Updated(u.participant.clone()),
        Catalogue::VoiceLeft(l) => Input::Left(*l),
        Catalogue::VoiceSignal(s) => Input::Signal(s.clone()),
        Catalogue::VoiceKeys(k) => Input::Keys(k.clone()),
        _ => return false,
    };
    let private = matches!(input, Input::Signal(_) | Input::Keys(_));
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
/// By default media goes through the host's TURN relay (`turn:` over UDP), and peers see only
/// the relay's address. The relay sees this device's address and the encrypted frames.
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
    /// Join deafened.
    pub self_deaf: bool,
}

/// What happens in a voice session.
#[derive(Debug, Clone)]
pub enum VoiceEvent {
    /// Someone joined the channel (no key package: that stays inside the session).
    Joined(VoiceParticipant),
    /// Someone changed mute or deafen, or a moderator did.
    Updated(VoiceParticipant),
    /// Someone left the channel.
    Left {
        /// The member.
        member: MemberId,
        /// Why.
        reason: VoiceLeftReason,
    },
    /// The media connection to a participant is up.
    Connected(MemberId),
    /// An Opus frame from a participant, decrypted.
    Audio {
        /// Who spoke.
        member: MemberId,
        /// The Opus frame.
        frame: Vec<u8>,
    },
    /// This member's keys moved to a new epoch (someone joined or left).
    Rekeyed(u32),
    /// The host listed another key for `member` than the one this client saw first, so the
    /// participant was skipped: no media and no keys go to it. Either the member replaced its
    /// key, or the host is putting itself in the member's place; compare
    /// [`Client::member_key_fingerprint`] with the member out of band.
    KeyChanged {
        /// The member whose key changed.
        member: MemberId,
    },
    /// The session ended: left, moved or disconnected by a moderator, the host went away, or
    /// the media relay ended the allocation (never replaced by a direct path).
    /// When moved, rejoin in `moved_to` with [`Client::join_voice`].
    Ended {
        /// Why, when the host said.
        reason: Option<VoiceLeftReason>,
        /// The channel a moderator moved this member to.
        moved_to: Option<ChannelId>,
    },
    /// Something was skipped safely (a peer whose key package did not verify, a refused
    /// signal); the text names no key or address.
    Warning(String),
}

/// One stay in a voice channel. Dropping it leaves the channel.
pub struct VoiceSession {
    community: CommunityId,
    channel: ChannelId,
    session: VoiceSessionId,
    input: Sender<Input>,
    events: Receiver<VoiceEvent>,
    can_send: Arc<AtomicBool>,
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

    /// Sends what `player` plays (discord.js's `connection.subscribe(player)`), instead of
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
        };
        self.client.command(self.community, None, body)?;
        let _ = self.input.send(Input::SetSelf { mute, deaf });
        Ok(())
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
    pub fn join_voice(
        &self,
        community: CommunityId,
        channel: ChannelId,
        options: VoiceOptions,
    ) -> Result<VoiceSession> {
        let me = self
            .community(&community)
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
        let refuse = |text: &str| {
            unroute();
            let _ = self.command(community, None, Leave {});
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
        let (out, events) = bounded(EVENT_QUEUE);
        let (cmds, cmd_rx) = unbounded();
        let can_send = Arc::new(AtomicBool::new(false));
        let (ready, started) = bounded(1);
        let start = media::Start {
            me,
            joined: joined.clone(),
            keys,
            paths,
            turn,
            notice,
            host_ip: options.host_ip,
            self_mute: options.self_mute,
            self_deaf: options.self_deaf,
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
