//! One stay in a voice channel without its transport: the roster and its keys, who offers a
//! connection to whom, a peer's signals that come before it, rekeying and the wait before a
//! new key seals, mute and deafen, and sealing and opening frames.
//!
//! A new epoch seals only once every peer it was made for said it installed the keys
//! ([`Signal::Keyed`]), or after [`ACTIVATE_WITHIN_MS`]: the host relays keys in a few hundred
//! milliseconds, and a frame sealed before they arrive cannot be opened. Frames go only to the
//! peers the sealing epoch was made for, so a newcomer gets nothing it cannot open.
//!
//! A peer keeps only two of a sender's epochs. A leave while an epoch is pending forces a third
//! at once, and a peer that installs both drops the one still sealing; so the pending epoch
//! seals first when the leaver had what seals and every peer that hears has it, and a forced
//! epoch seals once the peers that hear have it, a newcomer hearing once it says so too.
//!
//! A peer that is deafened (`self_deaf` or `server_deaf`) is wrapped no epoch and sent no
//! frame: one deafened from the start never holds this member's keys (a hosted bot runs inside
//! the host, ADR-0020). Deafening takes it out of the next epoch, and undeafening puts it back
//! into the next one; until that epoch seals for it, it hears nothing. While this stay is
//! deafened itself it installs no peer's keys and says it has none. The audio of a peer that
//! is server-muted or may not speak is dropped before it is opened (specification §8.12).
//!
//! Video (camera and screen share, [`super::video`]) is sealed with the same keys, so it goes
//! only where audio may go: to the peers the sealing epoch was made for, never to a deafened
//! one. Muting, `SPEAK` and server mute are about audio and leave video alone. A peer's camera
//! frames are opened only while it says `self_video`, its screen frames only while it says
//! `self_stream` (the host clears both when it loses `STREAM`); this stay seals its own only
//! while its own flag is on.
//!
//! Key changes are coalesced: an epoch is sent at most once per [`COALESCE_MS`]; joins, leaves
//! and deafen changes that land within that time after one go into a single next epoch, made
//! when it is over. Two changes rekey at once regardless: a leave while an epoch is pending
//! (that epoch went to the leaver, so it is replaced before it can seal), and a change that
//! leaves nobody to wrap to (it sends nothing).
//!
//! A `voice.keys` lost on the way is recovered (specification §8.12): a peer's frames that do
//! not open for want of a key for [`KEY_MISSING_MS`] make this stay ask that peer for its keys
//! again (`voice.keys.request`), at most once per [`REQUEST_EVERY_MS`] per peer. A peer that
//! asks is sent the sealing epoch again, its own entry alone, at most [`ANSWERS_PER_EPOCH`]
//! times per epoch: every answer spends this member's own `voice.keys` budget.
//!
//! It answers each input with [`Act`]s for the transport to carry out: str0m over UDP in the
//! native build, the browser's WebRTC in WebAssembly. Time is wall milliseconds, given in.

use std::collections::{BTreeMap, BTreeSet};

use zaun_community_protocol::command::object::VoiceParticipant;
use zaun_community_protocol::command::voice::{Joined, Keys as KeysBody};
use zaun_community_protocol::crypto::voice::VoiceError;
use zaun_community_protocol::event::{
    VoiceKeys, VoiceKeysRequest, VoiceLeft, VoiceLeftReason, VoiceSignal,
};
use zaun_community_protocol::ids::{ChannelId, MemberId, VoiceSessionId};

use super::keys::{AddError, StayKeys};
use super::signal::Signal;
use super::video::{self, VideoKind};

/// The longest a new epoch waits for its peers to say they installed it (RFC 9605 §4.4.1)
/// before it seals anyway: a peer that never says so (an older client) still has the keys.
pub(crate) const ACTIVATE_WITHIN_MS: u64 = 3_000;
/// Sealed signals kept for a voice session not yet known (it joins in the same breath): they
/// open once its key package is verified.
const EARLY_SIGNALS: usize = 8;
/// Voice sessions whose early signals are kept.
const EARLY_SESSIONS: usize = 16;
/// The shortest time between two epochs sent (`voice.keys`): changes within it are coalesced.
pub(crate) const COALESCE_MS: u64 = 1_000;
/// How long a peer's frames go without a key before its keys are asked for again.
pub(crate) const KEY_MISSING_MS: u64 = 2_000;
/// The shortest time between two `voice.keys.request`s to the same peer.
pub(crate) const REQUEST_EVERY_MS: u64 = 5_000;
/// Answers to one peer's requests per epoch: the original lost and one answer lost too.
pub(crate) const ANSWERS_PER_EPOCH: u8 = 2;

/// What happens in a voice session.
#[cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "the browser decodes frames itself and says when it connects"
    )
)]
#[derive(Debug, Clone)]
pub enum VoiceEvent {
    /// Someone joined the channel (no key package: that stays inside the session).
    Joined(VoiceParticipant),
    /// Someone changed mute or deafen, or a moderator did.
    Updated(VoiceParticipant),
    /// A VP8 frame of a participant's camera or screen share, opened (natively; a browser
    /// decodes its own).
    Video {
        /// Whose.
        member: MemberId,
        /// Camera or screen.
        kind: VideoKind,
        /// The VP8 frame.
        frame: Vec<u8>,
    },
    /// A participant's camera or screen share ended: its flag went off. Frames that still
    /// arrive for it are dropped. (Its leaving ends both, as [`VoiceEvent::Left`].)
    VideoEnded {
        /// Whose.
        member: MemberId,
        /// Camera or screen.
        kind: VideoKind,
    },
    /// A peer cannot decode this member's `kind` video until a key frame: encode the next
    /// frame given to [`VoiceSession::send_video`](super::VoiceSession::send_video) as one.
    KeyframeWanted {
        /// Camera or screen.
        kind: VideoKind,
    },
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
    /// A channel manager changed the channel's Opus bitrate (specification §8.12): encode this
    /// member's audio at this many bits per second from now on
    /// ([`VoiceSession::bitrate`](super::VoiceSession::bitrate) says it too).
    BitrateChanged(u32),
    /// The host listed another key for `member` than the one this client saw first, so the
    /// participant was skipped: no media and no keys go to it. Either the member replaced its
    /// key, or the host is putting itself in the member's place; compare
    /// [`Member::fingerprint`](crate::Member::fingerprint) with the member out of band.
    KeyChanged {
        /// The member whose key changed.
        member: MemberId,
    },
    /// The session ended: left, moved or disconnected by a moderator, the host went away, or
    /// the media relay ended the allocation (never replaced by a direct path).
    /// When moved, rejoin in `moved_to` with [`Channel::join`](crate::Channel::join).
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

/// What the host says about the channel, for the stay.
#[derive(Debug, Clone)]
pub(crate) enum HostInput {
    Joined(VoiceParticipant),
    Updated(VoiceParticipant),
    Left(VoiceLeft),
    Signal(VoiceSignal),
    Keys(VoiceKeys),
    /// A peer has no key for this member's sealing epoch.
    KeysRequest(VoiceKeysRequest),
    /// A channel's bitrate, from its `channel.updated` (any voice channel's: the stay keeps
    /// its own).
    Bitrate(ChannelId, u32),
    /// The host connection closed, or this member was removed.
    Gone,
}

/// What the transport does next.
#[cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "the browser transport looks the member up itself")
)]
#[derive(Debug)]
pub(crate) enum Act {
    /// Make a connection for `session`; `offer` when this side makes the offer.
    Open {
        session: VoiceSessionId,
        member: MemberId,
        offer: bool,
    },
    /// Drop the connection for `session`.
    Close(VoiceSessionId),
    /// A peer's signal, opened, for the connection that `Open` made.
    Signal(VoiceSessionId, Signal),
    /// Send `signal` to a peer through the host (`voice.signal`), sealed with
    /// [`Stay::seal_signal`].
    Tell {
        session: VoiceSessionId,
        member: MemberId,
        signal: Signal,
    },
    /// Publish this member's new keys (`voice.keys`), or one peer's entry again.
    Keys(KeysBody),
    /// Ask a peer to send its keys again (`voice.keys.request`).
    RequestKeys(MemberId),
    /// `session`'s `kind` video ended (its flag went off): show it no more.
    VideoEnded {
        #[cfg_attr(
            not(target_arch = "wasm32"),
            allow(dead_code, reason = "str0m's connection is found by member")
        )]
        session: VoiceSessionId,
        member: MemberId,
        kind: VideoKind,
    },
    /// This member's own `kind` flag went off (the host cleared it: `STREAM` lost): stop
    /// sending that video.
    StopVideo(
        #[cfg_attr(
            not(target_arch = "wasm32"),
            allow(dead_code, reason = "natively the stay drops the frames")
        )]
        VideoKind,
    ),
    /// Encode this member's audio at this many bits per second from now on: the channel's
    /// bitrate changed.
    Bitrate(u32),
    /// Tell the application.
    Event(VoiceEvent),
    /// The stay is over; tell the application and stop.
    End(VoiceEvent),
}

/// What the stay knows of another participant.
struct Peer {
    member: MemberId,
    /// Not deafened: this member's epochs are wrapped to it.
    listens: bool,
    /// Neither server-muted nor without `SPEAK`: its audio is played.
    audible: bool,
    /// It says it sends its camera (`self_video`).
    camera: bool,
    /// It says it shares a screen (`self_stream`).
    screen: bool,
}

impl Peer {
    const fn of(p: &VoiceParticipant) -> Self {
        Self {
            member: p.member_id,
            listens: listens(p),
            audible: audible(p),
            camera: p.self_video,
            screen: p.self_stream,
        }
    }

    const fn shows(&self, kind: VideoKind) -> bool {
        match kind {
            VideoKind::Camera => self.camera,
            VideoKind::Screen => self.screen,
        }
    }
}

/// Whether `p` hears: neither it nor a moderator deafened it.
const fn listens(p: &VoiceParticipant) -> bool {
    !p.self_deaf && !p.server_deaf
}

/// Whether `p`'s audio may be played (specification §8.12: a client MUST NOT play a
/// participant that is server-muted or has `can_speak: false`).
const fn audible(p: &VoiceParticipant) -> bool {
    !p.server_mute && p.can_speak
}

pub(crate) struct Stay {
    me: MemberId,
    my_session: VoiceSessionId,
    /// The voice channel.
    channel: ChannelId,
    /// Its Opus bitrate (bits per second), as the host last said.
    bitrate: u32,
    keys: StayKeys,
    peers: BTreeMap<VoiceSessionId, Peer>,
    /// Sealed signals of voice sessions not yet known.
    early: BTreeMap<VoiceSessionId, Vec<Vec<u8>>>,
    self_mute: bool,
    self_deaf: bool,
    server_mute: bool,
    server_deaf: bool,
    can_speak: bool,
    /// This member's own `self_video` and `self_stream`: its frames of each are sealed only
    /// while it is on.
    camera: bool,
    screen: bool,
    /// Never undeafened, whatever it is told: a hosted bot's stay (ADR-0020).
    never_listen: bool,
    /// The newest epoch, waiting for its peers before it seals.
    pending: Option<Pending>,
    /// Another rekey is due once the pending epoch seals (someone joined meanwhile).
    deferred: bool,
    /// The peers the sealing epoch was made for that have it (or whose wait is over): the only
    /// ones frames go to.
    hears: BTreeSet<VoiceSessionId>,
    /// The sealing epoch's peers that have not said they installed it (newcomers when a forced
    /// epoch sealed early): each hears once it says so, all of them at its deadline.
    late: Option<Pending>,
    /// When the last epoch was sent: the next one waits until [`COALESCE_MS`] after it.
    last_sent: Option<u64>,
    /// A coalesced rekey: when it is made, and whether it is forced (a leave).
    due: Option<(u64, bool)>,
    /// Peers whose frames did not open for want of a key, since when. Kept per peer stay;
    /// a peer's entry goes when its frames open or it leaves.
    missing: BTreeMap<VoiceSessionId, u64>,
    /// When each peer was last asked for its keys; goes when the peer leaves.
    asked: BTreeMap<VoiceSessionId, u64>,
    /// Answers sent to each peer's requests: the epoch and how many; goes when it leaves.
    answered: BTreeMap<VoiceSessionId, (u32, u8)>,
}

/// An epoch made and sent, not yet sealing.
struct Pending {
    epoch: u32,
    /// The peers it was made for.
    recipients: BTreeSet<VoiceSessionId>,
    /// Those that have not said they installed it.
    waiting: BTreeSet<VoiceSessionId>,
    /// Wall ms at which it seals anyway.
    deadline: u64,
    /// Made for a leave: it seals once the peers that hear have it.
    forced: bool,
}

impl Pending {
    /// Whether every peer in `hears` said it installed it.
    fn heard_by(&self, hears: &BTreeSet<VoiceSessionId>) -> bool {
        self.waiting.is_disjoint(hears)
    }
}

impl Stay {
    pub(crate) fn new(
        me: MemberId,
        joined: &Joined,
        keys: StayKeys,
        self_mute: bool,
        self_deaf: bool,
        never_listen: bool,
    ) -> Self {
        let mine = joined.participants.iter().find(|p| p.member_id == me);
        Self {
            me,
            my_session: joined.voice_session,
            channel: joined.channel_id,
            bitrate: joined.bitrate,
            keys,
            peers: BTreeMap::new(),
            early: BTreeMap::new(),
            self_mute,
            self_deaf: self_deaf || never_listen,
            server_mute: mine.is_some_and(|p| p.server_mute),
            server_deaf: mine.is_some_and(|p| p.server_deaf),
            can_speak: mine.is_none_or(|p| p.can_speak),
            camera: mine.is_some_and(|p| p.self_video),
            screen: mine.is_some_and(|p| p.self_stream),
            never_listen,
            pending: None,
            deferred: false,
            hears: BTreeSet::new(),
            late: None,
            last_sent: None,
            due: None,
            missing: BTreeMap::new(),
            asked: BTreeMap::new(),
            answered: BTreeMap::new(),
        }
    }

    /// The channel's Opus bitrate in bits per second: every participant encodes its audio at
    /// it.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(
            dead_code,
            reason = "natively the session keeps it, from `Act::Bitrate`"
        )
    )]
    pub(crate) const fn bitrate(&self) -> u32 {
        self.bitrate
    }

    /// Whether frames go out: not muted by this member or a moderator, and allowed to speak.
    pub(crate) const fn can_send(&self) -> bool {
        !self.self_mute && !self.server_mute && self.can_speak
    }

    pub(crate) const fn deafened(&self) -> bool {
        self.self_deaf || self.server_deaf
    }

    /// The participants already in the channel: verify each and offer it a connection.
    pub(crate) fn begin(&mut self, joined: &Joined, wall: u64) -> Vec<Act> {
        let mut acts = Vec::new();
        for p in &joined.participants {
            if p.voice_session == self.my_session || p.member_id == self.me {
                continue;
            }
            if self.add_peer(p, &mut acts) {
                acts.push(Act::Open {
                    session: p.voice_session,
                    member: p.member_id,
                    offer: true,
                });
            }
        }
        self.rekey(wall, false, &mut acts);
        acts
    }

    pub(crate) fn on_host(&mut self, input: HostInput, wall: u64) -> Vec<Act> {
        let mut acts = Vec::new();
        match input {
            HostInput::Gone => acts.push(Act::End(VoiceEvent::Ended {
                reason: None,
                moved_to: None,
            })),
            // Another channel's, or the same again (any other setting changed).
            HostInput::Bitrate(channel, bps) if channel != self.channel || bps == self.bitrate => {}
            HostInput::Bitrate(_, bps) => {
                self.bitrate = bps;
                acts.push(Act::Bitrate(bps));
                acts.push(Act::Event(VoiceEvent::BitrateChanged(bps)));
            }
            // Only this stay's own end: leaving another channel to join this one names the old one.
            HostInput::Left(l) if l.voice_session == self.my_session => {
                acts.push(Act::End(VoiceEvent::Ended {
                    reason: Some(l.reason),
                    moved_to: l.moved_to,
                }));
            }
            HostInput::Joined(p) => {
                if p.member_id != self.me && self.add_peer(&p, &mut acts) {
                    acts.push(Act::Open {
                        session: p.voice_session,
                        member: p.member_id,
                        offer: false,
                    });
                    for data in self.early.remove(&p.voice_session).unwrap_or_default() {
                        self.on_signal(p.voice_session, &data, wall, &mut acts);
                    }
                    self.rekey(wall, false, &mut acts);
                }
                acts.push(Act::Event(VoiceEvent::Joined(public(p))));
            }
            HostInput::Updated(p) => {
                if p.member_id == self.me {
                    self.server_mute = p.server_mute;
                    self.server_deaf = p.server_deaf;
                    self.can_speak = p.can_speak;
                    for (kind, on) in [
                        (VideoKind::Camera, p.self_video),
                        (VideoKind::Screen, p.self_stream),
                    ] {
                        if self.video_on(kind) && !on {
                            acts.push(Act::StopVideo(kind));
                        }
                        self.set_video(kind, on);
                    }
                } else {
                    self.peer_updated(&p, wall, &mut acts);
                }
                acts.push(Act::Event(VoiceEvent::Updated(public(p))));
            }
            HostInput::Left(l) => {
                if self.peers.remove(&l.voice_session).is_some() {
                    acts.push(Act::Close(l.voice_session));
                }
                self.early.remove(&l.voice_session);
                self.forget(&l.voice_session);
                let had = self.stop_hearing(&l.voice_session);
                if self.keys.remove(&l.voice_session).is_some() {
                    // The leaver must not open what comes next: rekey now, even over a
                    // pending epoch (which it had). The peers that hear would then drop the
                    // sealing epoch for the two newer ones, so the pending one seals first
                    // when they all have it and the leaver had nothing less.
                    if had
                        && self
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.heard_by(&self.hears))
                    {
                        self.deferred = false;
                        self.activate(wall, &mut acts);
                    }
                    self.rekey(wall, true, &mut acts);
                }
                self.activate_if_ready(wall, &mut acts);
                acts.push(Act::Event(VoiceEvent::Left {
                    member: l.member_id,
                    reason: l.reason,
                }));
            }
            HostInput::Signal(s) if self.peers.contains_key(&s.voice_session) => {
                self.on_signal(s.voice_session, s.data.as_bytes(), wall, &mut acts);
            }
            HostInput::Signal(s) => self.keep_early(s.voice_session, s.data.as_bytes()),
            // Deafened, this stay installs no peer's keys: a hosted bot's never reach the
            // host's memory unwrapped, and a member that undeafens gets the next epoch.
            HostInput::Keys(_) if self.deafened() => {}
            HostInput::Keys(k) => {
                match self.keys.accept(
                    &k.voice_session,
                    k.sender_keys.as_bytes(),
                    k.wrapped.as_bytes(),
                ) {
                    Ok(epoch) => {
                        // Its key is here: nothing to ask for, until a frame says otherwise.
                        self.missing.remove(&k.voice_session);
                        if let Some(peer) = self.peers.get(&k.voice_session) {
                            acts.push(Act::Tell {
                                session: k.voice_session,
                                member: peer.member,
                                signal: Signal::Keyed { epoch },
                            });
                        }
                    }
                    // The same epoch again: an answer to a request that crossed the original.
                    Err(VoiceError::StaleEpoch) => {}
                    Err(e) => acts.push(Act::Event(VoiceEvent::Warning(format!(
                        "a participant's keys were refused ({e})"
                    )))),
                }
            }
            HostInput::KeysRequest(r) => self.answer(&r, &mut acts),
        }
        acts
    }

    /// A peer asks for the sealing epoch again: its own entry is resent as it was, if that
    /// epoch was wrapped to it, it still listens, and it has not had its answers.
    fn answer(&mut self, r: &VoiceKeysRequest, acts: &mut Vec<Act>) {
        let known = self
            .peers
            .get(&r.voice_session)
            .is_some_and(|p| p.member == r.from && p.listens);
        let Some(body) = known.then(|| self.keys.resend(&r.voice_session)).flatten() else {
            return;
        };
        let count = match self.answered.get(&r.voice_session) {
            Some(&(epoch, n)) if epoch == body.epoch => n,
            _ => 0,
        };
        if count >= ANSWERS_PER_EPOCH {
            return;
        }
        self.answered
            .insert(r.voice_session, (body.epoch, count + 1));
        acts.push(Act::Keys(body));
    }

    /// Forgets what this stay noted of `session`'s keys.
    fn forget(&mut self, session: &VoiceSessionId) {
        self.missing.remove(session);
        self.asked.remove(session);
        self.answered.remove(session);
    }

    /// The peers whose keys are to be asked for at `wall`, and when the next one is.
    fn requests_due(&self, wall: u64) -> (Vec<VoiceSessionId>, Option<u64>) {
        let mut due = Vec::new();
        let mut next: Option<u64> = None;
        for (session, since) in &self.missing {
            // Only frames that were to be played or shown start a wait (see `open` and
            // `open_video`); deafened, this stay installs no keys to ask for.
            if self.deafened() || !self.peers.contains_key(session) {
                continue;
            }
            let after_ask = self
                .asked
                .get(session)
                .map_or(0, |asked| asked + REQUEST_EVERY_MS);
            let at = (since + KEY_MISSING_MS).max(after_ask);
            if at <= wall {
                due.push(*session);
            } else {
                next = Some(next.map_or(at, |n| n.min(at)));
            }
        }
        (due, next)
    }

    /// A peer's sealed signal: it must open under the peer's verified key package and member
    /// key, for this stay. `Keyed` is the stay's; the rest goes to the peer's connection.
    fn on_signal(&mut self, session: VoiceSessionId, data: &[u8], wall: u64, acts: &mut Vec<Act>) {
        let payload = match self.keys.open_signal(&session, data) {
            Ok(payload) => payload,
            // The same signal again: a retry the host relayed twice.
            Err(VoiceError::Replay) => return,
            Err(e) => {
                return acts.push(Act::Event(VoiceEvent::Warning(format!(
                    "a participant's signal was refused ({e})"
                ))));
            }
        };
        match Signal::decode(&payload) {
            Some(Signal::Keyed { epoch }) => self.keyed(session, epoch, wall, acts),
            Some(signal) => acts.push(Act::Signal(session, signal)),
            None => acts.push(warning("a signal did not decode")),
        }
    }

    /// `session` installed this member's `epoch`.
    fn keyed(&mut self, session: VoiceSessionId, epoch: u32, wall: u64, acts: &mut Vec<Act>) {
        if let Some(p) = self.pending.as_mut()
            && p.epoch == epoch
        {
            p.waiting.remove(&session);
        }
        if let Some(late) = self.late.as_mut()
            && late.epoch == epoch
            && late.waiting.remove(&session)
        {
            self.hears.insert(session);
            if late.waiting.is_empty() {
                self.late = None;
            }
        }
        self.activate_if_ready(wall, acts);
    }

    /// `signal` for `session`'s peer, sealed to its key package and signed (`voice.signal`
    /// `data`). The text of an error names no key or address.
    pub(crate) fn seal_signal(
        &mut self,
        session: &VoiceSessionId,
        signal: &Signal,
    ) -> Result<Vec<u8>, String> {
        let payload = signal
            .encode()
            .ok_or_else(|| "a signal was too large to send".to_owned())?;
        self.keys
            .seal_signal(session, &payload)
            .map_err(|e| format!("a signal could not be sealed ({e})"))
    }

    /// A peer's mute, deafen or `SPEAK` changed: its audio plays or not from now on. Deafened,
    /// it hears nothing more and the next epoch leaves it out; undeafened, the next epoch is
    /// wrapped to it too. Either rekey waits for a pending epoch, as a join's does.
    fn peer_updated(&mut self, p: &VoiceParticipant, wall: u64, acts: &mut Vec<Act>) {
        let Some(peer) = self.peers.get_mut(&p.voice_session) else {
            return;
        };
        peer.audible = audible(p);
        for kind in VideoKind::ALL {
            if peer.shows(kind) && !Peer::of(p).shows(kind) {
                acts.push(Act::VideoEnded {
                    session: p.voice_session,
                    member: peer.member,
                    kind,
                });
            }
        }
        peer.camera = p.self_video;
        peer.screen = p.self_stream;
        let now = listens(p);
        if peer.listens == now {
            return;
        }
        peer.listens = now;
        self.keys.set_listening(&p.voice_session, now);
        if !now {
            self.stop_hearing(&p.voice_session);
        }
        self.rekey(wall, false, acts);
        self.activate_if_ready(wall, acts);
    }

    /// `session` hears nothing more: no frames, and the pending epoch neither waits for it
    /// nor seals for it. Returns whether it had the sealing epoch.
    fn stop_hearing(&mut self, session: &VoiceSessionId) -> bool {
        let mut had = self.hears.remove(session);
        if let Some(late) = self.late.as_mut() {
            had |= late.waiting.remove(session);
            if late.waiting.is_empty() {
                self.late = None;
            }
        }
        if let Some(p) = self.pending.as_mut() {
            p.recipients.remove(session);
            p.waiting.remove(session);
        }
        had
    }

    /// A pending epoch seals once its wait is over, whoever said they have it, and the sealing
    /// epoch's late peers hear.
    pub(crate) fn on_time(&mut self, wall: u64) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.late.as_ref().is_some_and(|l| l.deadline <= wall)
            && let Some(late) = self.late.take()
        {
            self.hears.extend(late.waiting);
        }
        if self.pending.as_ref().is_some_and(|p| p.deadline <= wall) {
            self.activate(wall, &mut acts);
        }
        if let Some((at, forced)) = self.due
            && at <= wall
        {
            self.due = None;
            self.rekey(wall, forced, &mut acts);
            self.activate_if_ready(wall, &mut acts);
        }
        let (requests, _) = self.requests_due(wall);
        for session in requests {
            if let Some(peer) = self.peers.get(&session) {
                self.asked.insert(session, wall);
                acts.push(Act::RequestKeys(peer.member));
            }
        }
        acts
    }

    /// The pending epoch seals once every peer it was made for has it; a forced one once the
    /// peers that hear have it.
    fn activate_if_ready(&mut self, wall: u64, acts: &mut Vec<Act>) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.waiting.is_empty() || (p.forced && p.heard_by(&self.hears)))
        {
            self.activate(wall, acts);
        }
    }

    /// The pending epoch seals, for the peers it was made for that have it (all of them once
    /// its wait is over; the others hear once they say so); a deferred rekey follows.
    fn activate(&mut self, wall: u64, acts: &mut Vec<Act>) {
        let Some(mut p) = self.pending.take() else {
            return;
        };
        self.keys.activate();
        if p.deadline <= wall {
            p.waiting.clear();
        }
        self.hears = p.recipients.difference(&p.waiting).copied().collect();
        self.late = (!p.waiting.is_empty()).then_some(p);
        if std::mem::take(&mut self.deferred) {
            self.rekey(wall, false, acts);
        }
    }

    /// Whether frames go to `session`: the sealing epoch was made for it.
    pub(crate) fn sends_to(&self, session: &VoiceSessionId) -> bool {
        self.hears.contains(session)
    }

    /// When [`on_time`](Self::on_time) has something to do.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(dead_code, reason = "the browser stay runs on the client's tick")
    )]
    pub(crate) fn next_deadline(&self) -> Option<u64> {
        // At wall 0 nothing counts as due yet, so this is the earliest request to make.
        let (_, request) = self.requests_due(0);
        [self.pending.as_ref(), self.late.as_ref()]
            .into_iter()
            .flatten()
            .map(|p| p.deadline)
            .chain(self.due.map(|(at, _)| at))
            .chain(request)
            .min()
    }

    pub(crate) fn set_self(&mut self, mute: Option<bool>, deaf: Option<bool>) {
        self.self_mute = mute.unwrap_or(self.self_mute);
        self.self_deaf = deaf.unwrap_or(self.self_deaf) || self.never_listen;
    }

    /// `frame` sealed for every peer; `None` while muted or before the first epoch is active.
    pub(crate) fn seal(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        if !self.can_send() {
            return None;
        }
        self.keys.seal(frame).ok()
    }

    /// Whether `session`'s frames are played: this stay is not deafened, and the peer is
    /// neither server-muted nor without `SPEAK`.
    pub(crate) fn plays(&self, session: &VoiceSessionId) -> bool {
        !self.deafened() && self.peers.get(session).is_some_and(|p| p.audible)
    }

    /// A frame from `session`, opened, and who sent it; `None` when it is not played
    /// ([`Self::plays`]), or for a frame that does not open. A frame whose key this stay
    /// lacks starts the wait before the peer is asked for its keys ([`KEY_MISSING_MS`]).
    pub(crate) fn open(
        &mut self,
        session: &VoiceSessionId,
        data: &[u8],
        wall: u64,
    ) -> Option<(MemberId, Vec<u8>)> {
        if !self.plays(session) {
            return None;
        }
        let member = self.peers.get(session)?.member;
        match self.keys.open(session, data) {
            Ok(frame) => {
                self.missing.remove(session);
                Some((member, frame))
            }
            Err(VoiceError::UnknownKid) => {
                self.missing.entry(*session).or_insert(wall);
                None
            }
            Err(_) => None,
        }
    }

    /// Whether this member's own `kind` flag is on: its frames of that kind are sealed.
    pub(crate) const fn video_on(&self, kind: VideoKind) -> bool {
        match kind {
            VideoKind::Camera => self.camera,
            VideoKind::Screen => self.screen,
        }
    }

    /// This member's own `kind` flag, as the host accepted it.
    pub(crate) const fn set_video(&mut self, kind: VideoKind, on: bool) {
        match kind {
            VideoKind::Camera => self.camera = on,
            VideoKind::Screen => self.screen = on,
        }
    }

    /// A VP8 frame of this member's `kind` video sealed for every peer (its clear byte first,
    /// [`super::video`]); `None` while its flag is off, before the first epoch is active, or
    /// for an empty frame. Mute and `SPEAK` do not apply: they are about audio.
    pub(crate) fn seal_video(&mut self, kind: VideoKind, frame: &[u8]) -> Option<Vec<u8>> {
        if !self.video_on(kind) {
            return None;
        }
        let clear = video::clear_byte(frame)?;
        let sealed = self
            .keys
            .seal_bound(&video::metadata(kind, clear), frame)
            .ok()?;
        Some(video::join(clear, &sealed))
    }

    /// Whether `session`'s `kind` frames are opened: it says it sends that video. Deafened,
    /// this stay has no keys to open them with (and peers send it none).
    pub(crate) fn shows(&self, session: &VoiceSessionId, kind: VideoKind) -> bool {
        !self.deafened() && self.peers.get(session).is_some_and(|p| p.shows(kind))
    }

    /// A `kind` frame from `session`, opened (the VP8 frame), and who sent it; `None` when it
    /// is not shown ([`Self::shows`]), or for a frame that does not open or whose clear byte
    /// is not the frame's. A missing key starts the wait before the peer is asked again, as
    /// for audio.
    pub(crate) fn open_video(
        &mut self,
        session: &VoiceSessionId,
        kind: VideoKind,
        data: &[u8],
        wall: u64,
    ) -> Option<(MemberId, Vec<u8>)> {
        if !self.shows(session, kind) {
            return None;
        }
        let member = self.peers.get(session)?.member;
        let (clear, sealed) = video::split(data)?;
        match self
            .keys
            .open_bound(session, &video::metadata(kind, clear), sealed)
        {
            Ok(frame) if video::clear_byte(&frame) == Some(clear) => {
                self.missing.remove(session);
                Some((member, frame))
            }
            Ok(_) => None,
            Err(VoiceError::UnknownKid) => {
                self.missing.entry(*session).or_insert(wall);
                None
            }
            Err(_) => None,
        }
    }

    /// Whom `session` belongs to, while it is a peer.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(dead_code, reason = "the browser transport's; str0m keeps its own")
    )]
    pub(crate) fn member(&self, session: &VoiceSessionId) -> Option<MemberId> {
        self.peers.get(session).map(|p| p.member)
    }

    fn add_peer(&mut self, p: &VoiceParticipant, acts: &mut Vec<Act>) -> bool {
        match self.keys.add(p) {
            Ok(true) => {
                let peer = Peer::of(p);
                self.keys.set_listening(&p.voice_session, peer.listens);
                self.peers.insert(p.voice_session, peer);
                true
            }
            Ok(false) => false,
            Err(e) => {
                acts.push(Act::Event(refusal(p.member_id, e)));
                false
            }
        }
    }

    fn keep_early(&mut self, session: VoiceSessionId, sealed: &[u8]) {
        if !self.early.contains_key(&session) && self.early.len() >= EARLY_SESSIONS {
            return;
        }
        let list = self.early.entry(session).or_default();
        if list.len() < EARLY_SIGNALS {
            list.push(sealed.to_vec());
        }
    }

    /// Makes the next epoch if the peers changed. While one is pending, a join waits for it
    /// (`urgent` false); a leave does not.
    fn rekey(&mut self, wall: u64, urgent: bool, acts: &mut Vec<Act>) {
        if !self.keys.needs_rekey() {
            return;
        }
        if self.pending.is_some() && !urgent {
            self.deferred = true;
            return;
        }
        // An epoch for somebody waits until COALESCE_MS after the last one sent; whatever
        // changes meanwhile goes into it. One for nobody sends nothing and is made at once,
        // and so does a leave over a pending epoch: that epoch went to the leaver, and must be
        // replaced before it seals.
        let sends = self.peers.values().any(|p| p.listens);
        let over_pending = urgent && self.pending.is_some();
        if let Some(at) = self.last_sent.map(|t| t + COALESCE_MS)
            && sends
            && !over_pending
            && wall < at
        {
            let forced = urgent || self.due.is_some_and(|(_, f)| f);
            self.due = Some((at, forced));
            return;
        }
        self.due = None;
        self.deferred = false;
        match self.keys.rekey(wall) {
            Ok((epoch, body)) => {
                match body {
                    Some(body) => {
                        self.last_sent = Some(wall);
                        acts.push(Act::Keys(body));
                        let recipients: BTreeSet<VoiceSessionId> = self
                            .peers
                            .iter()
                            .filter(|(_, p)| p.listens)
                            .map(|(s, _)| *s)
                            .collect();
                        self.pending = Some(Pending {
                            epoch,
                            waiting: recipients.clone(),
                            recipients,
                            deadline: wall + ACTIVATE_WITHIN_MS,
                            forced: urgent,
                        });
                    }
                    None => {
                        self.keys.activate();
                        self.pending = None;
                        self.hears.clear();
                        self.late = None;
                    }
                }
                acts.push(Act::Event(VoiceEvent::Rekeyed(epoch)));
            }
            Err(e) => acts.push(Act::Event(VoiceEvent::Warning(format!(
                "rekey failed: {e}"
            )))),
        }
    }
}

fn warning(text: &str) -> Act {
    Act::Event(VoiceEvent::Warning(text.into()))
}

/// What the application hears about a participant that was skipped.
pub(crate) fn refusal(member: MemberId, e: AddError) -> VoiceEvent {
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
pub(crate) fn public(mut p: VoiceParticipant) -> VoiceParticipant {
    p.key_package = None;
    p.member_public_key = None;
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::tests::Memory;
    use zaun_community_protocol::command::object::{IcePolicy, Opaque};
    use zaun_community_protocol::crypto::SecretKey;
    use zaun_community_protocol::ids::CommunityId;

    const C: CommunityId = CommunityId::from_bytes([1; 32]);
    const CH: ChannelId = ChannelId::from_bytes([2; 16]);

    struct Who {
        key: SecretKey,
        id: MemberId,
        session: VoiceSessionId,
        package: Vec<u8>,
    }

    /// A participant with its stay's keys, which go into the stay `stay` makes.
    fn who(n: u8) -> (Who, StayKeys) {
        let key = SecretKey::generate().unwrap();
        let id = MemberId::from_bytes([n; 16]);
        let keys = StayKeys::new(key.clone(), C, CH, id, 0, Box::new(Memory::default())).unwrap();
        let w = Who {
            key,
            id,
            session: VoiceSessionId::from_bytes([n; 16]),
            package: keys.key_package(),
        };
        (w, keys)
    }

    fn participant(w: &Who) -> VoiceParticipant {
        VoiceParticipant {
            member_id: w.id,
            voice_session: w.session,
            key_package: Some(Opaque(w.package.clone())),
            member_public_key: Some(w.key.public_key()),
            self_mute: false,
            self_deaf: false,
            server_mute: false,
            server_deaf: false,
            can_speak: true,
            self_video: false,
            self_stream: false,
        }
    }

    /// `w` joins with everyone in `there` already in the channel.
    fn join(w: &Who, keys: StayKeys, there: &[&Who], wall: u64) -> (Stay, Vec<Act>) {
        let mut participants: Vec<VoiceParticipant> =
            there.iter().map(|o| participant(o)).collect();
        participants.push(participant(w));
        let joined = Joined {
            channel_id: CH,
            voice_session: w.session,
            participants,
            ice_servers: Vec::new(),
            ice_policy: IcePolicy::Relay,
            mesh_max: 8,
            bitrate: 64_000,
        };
        let mut stay = Stay::new(w.id, &joined, keys, false, false, false);
        let acts = stay.begin(&joined, wall);
        (stay, acts)
    }

    fn keys_in(acts: &[Act]) -> Option<&KeysBody> {
        acts.iter().find_map(|a| match a {
            Act::Keys(k) => Some(k),
            _ => None,
        })
    }

    /// `from`'s `voice.keys` as the host hands it to `to`.
    fn deliver(body: &KeysBody, from: &Who, to: &Who) -> HostInput {
        let mine = body.keys.iter().find(|k| k.to == to.id).unwrap();
        HostInput::Keys(VoiceKeys {
            from: from.id,
            voice_session: from.session,
            epoch: body.epoch,
            sender_keys: body.sender_keys.clone(),
            wrapped: mine.wrapped.clone(),
        })
    }

    /// The `Keyed` `from`'s stay told `to`, sealed by it, as the host relays it.
    fn told(stay: &mut Stay, acts: &[Act], from: &Who, to: &Who) -> HostInput {
        let signal = acts
            .iter()
            .find_map(|a| match a {
                Act::Tell {
                    session, signal, ..
                } if *session == to.session => Some(signal.clone()),
                _ => None,
            })
            .expect("a Keyed was told");
        assert!(matches!(signal, Signal::Keyed { .. }));
        HostInput::Signal(VoiceSignal {
            from: from.id,
            voice_session: from.session,
            data: Opaque(stay.seal_signal(&to.session, &signal).unwrap()),
        })
    }

    #[test]
    fn a_new_epoch_seals_only_once_its_peer_said_it_has_the_keys() {
        let ((a, ka), (b, kb)) = (who(1), who(2));
        let (mut sa, acts) = join(&a, ka, &[], 0);
        assert!(keys_in(&acts).is_none(), "alone, nothing is sent");
        assert!(
            sa.seal(b"to nobody").is_some(),
            "alone, the epoch seals at once"
        );

        // b joins: each makes an epoch for the other and waits for it to be installed.
        let (mut sb, b_acts) = join(&b, kb, &[&a], 10);
        let a_acts = sa.on_host(HostInput::Joined(participant(&b)), 20);
        let (body_a, body_b) = (keys_in(&a_acts).unwrap(), keys_in(&b_acts).unwrap());
        assert!(!sa.sends_to(&b.session) && !sb.sends_to(&a.session));

        // a installs b's keys and says so; b seals for a from then on, and a opens it.
        let a_got = sa.on_host(deliver(body_b, &b, &a), 400);
        assert!(
            !sb.sends_to(&a.session),
            "nothing before a said it has the keys"
        );
        assert!(sb.on_host(told(&mut sa, &a_got, &a, &b), 900).is_empty());
        assert!(sb.sends_to(&a.session));
        let frame = sb.seal(b"from b").unwrap();
        assert_eq!(sa.open(&b.session, &frame, 950).unwrap().1, b"from b");

        // The other way round: a's epoch waits for b's word, its old one never reached b.
        let b_got = sb.on_host(deliver(body_a, &a, &b), 1_000);
        assert!(!sa.sends_to(&b.session));
        sa.on_host(told(&mut sb, &b_got, &b, &a), 1_500);
        assert!(sa.sends_to(&b.session));
        let frame = sa.seal(b"from a").unwrap();
        assert_eq!(sb.open(&a.session, &frame, 1_600).unwrap().1, b"from a");
    }

    #[test]
    fn an_epoch_nobody_acknowledges_seals_after_the_wait() {
        let ((a, ka), (b, _)) = (who(1), who(2));
        let (mut sa, _) = join(&a, ka, &[], 0);
        sa.on_host(HostInput::Joined(participant(&b)), 100);
        assert_eq!(sa.next_deadline(), Some(100 + ACTIVATE_WITHIN_MS));
        assert!(sa.on_time(99 + ACTIVATE_WITHIN_MS).is_empty());
        assert!(!sa.sends_to(&b.session));
        sa.on_time(100 + ACTIVATE_WITHIN_MS);
        assert!(
            sa.sends_to(&b.session),
            "an older peer that never says so has the keys"
        );
        assert_eq!(sa.next_deadline(), None);
    }

    #[test]
    fn a_join_waits_for_the_pending_epoch_and_a_leave_does_not() {
        let ((a, ka), (b, kb), (c, _)) = (who(1), who(2), who(3));
        let (mut sa, _) = join(&a, ka, &[], 0);
        let (mut sb, _) = join(&b, kb, &[&a], 0);
        let first = sa.on_host(HostInput::Joined(participant(&b)), 10);
        // c joins before b has a's keys: no second epoch yet.
        let later = sa.on_host(HostInput::Joined(participant(&c)), 20);
        assert!(keys_in(&later).is_none());
        // b's word seals the first epoch (for b only) and makes the next one, for b and c
        // (a second after the first: changes within it would wait for it, see below).
        let b_got = sb.on_host(deliver(keys_in(&first).unwrap(), &a, &b), 30);
        let next = sa.on_host(told(&mut sb, &b_got, &b, &a), 1_040);
        assert!(sa.sends_to(&b.session) && !sa.sends_to(&c.session));
        let to: Vec<MemberId> = keys_in(&next).unwrap().keys.iter().map(|k| k.to).collect();
        assert_eq!(to.len(), 2);
        // c leaves while that epoch is pending: the rekey without it does not wait.
        let left = sa.on_host(
            HostInput::Left(VoiceLeft {
                channel_id: CH,
                member_id: c.id,
                voice_session: c.session,
                reason: VoiceLeftReason::Left,
                moved_to: None,
            }),
            2_050,
        );
        let to: Vec<MemberId> = keys_in(&left).unwrap().keys.iter().map(|k| k.to).collect();
        assert_eq!(to, vec![b.id]);
    }

    fn left(w: &Who) -> HostInput {
        HostInput::Left(VoiceLeft {
            channel_id: CH,
            member_id: w.id,
            voice_session: w.session,
            reason: VoiceLeftReason::Left,
            moved_to: None,
        })
    }

    fn opens(stay: &mut Stay, from: &Who, frame: &[u8]) -> Option<Vec<u8>> {
        stay.open(&from.session, frame, 0).map(|(_, f)| f)
    }

    /// a, b and d in the channel with a's first epoch sealing; c joins and a makes the next
    /// epoch for b, c and d, which b and d install. Returns the stays and that epoch.
    fn three_hear_and_c_joins() -> (Vec<Who>, Stay, Stay, Stay, Stay, KeysBody) {
        let ((a, ka), (b, kb), (c, kc), (d, kd)) = (who(1), who(2), who(3), who(4));
        let (mut sa, first) = join(&a, ka, &[&b, &d], 0);
        let (mut sb, _) = join(&b, kb, &[&a, &d], 0);
        let (mut sd, _) = join(&d, kd, &[&a, &b], 0);
        let first = keys_in(&first).unwrap();
        for (s, w) in [(&mut sb, &b), (&mut sd, &d)] {
            let got = s.on_host(deliver(first, &a, w), 10);
            sa.on_host(told(s, &got, w, &a), 20);
        }
        assert!(sa.sends_to(&b.session) && sa.sends_to(&d.session));
        let frame = sa.seal(b"first").unwrap();
        assert_eq!(opens(&mut sb, &a, &frame).unwrap(), b"first");

        let (sc, _) = join(&c, kc, &[&a, &b, &d], 1_100);
        let joined = sa.on_host(HostInput::Joined(participant(&c)), 1_100);
        let next = keys_in(&joined).unwrap().clone();
        sd.on_host(deliver(&next, &a, &d), 1_200);
        (vec![a, b, c, d], sa, sb, sc, sd, next)
    }

    #[test]
    fn a_leave_over_a_pending_epoch_its_hearers_have_does_not_cut_them_off() {
        let (w, mut sa, mut sb, mut sc, mut sd, next) = three_hear_and_c_joins();
        let (a, b, c, d) = (&w[0], &w[1], &w[2], &w[3]);
        let got = sb.on_host(deliver(&next, a, b), 1_200);
        sa.on_host(told(&mut sb, &got, b, a), 1_300);

        // d leaves before c said it has the pending epoch: a rekeys for b and c at once.
        let forced = sa.on_host(left(d), 2_400);
        let forced = keys_in(&forced).unwrap();
        assert!(!sa.sends_to(&d.session));
        // b installs it, its word still on the way: b keeps two of a's epochs, and the one a
        // seals with must be one of them.
        let got = sb.on_host(deliver(forced, a, b), 2_500);
        let frame = sa.seal(b"while b's word travels").unwrap();
        assert_eq!(
            opens(&mut sb, a, &frame).unwrap(),
            b"while b's word travels"
        );

        // b's word seals the new epoch: b hears it, the leaver opens nothing from then on,
        // and c, not yet keyed, gets nothing.
        sa.on_host(told(&mut sb, &got, b, a), 2_600);
        assert!(sa.sends_to(&b.session) && !sa.sends_to(&c.session));
        let frame = sa.seal(b"after d left").unwrap();
        assert_eq!(opens(&mut sb, a, &frame).unwrap(), b"after d left");
        assert!(
            opens(&mut sd, a, &frame).is_none(),
            "the leaver opens nothing"
        );

        // c says it has the keys and hears from then on.
        let got = sc.on_host(deliver(forced, a, c), 2_700);
        sa.on_host(told(&mut sc, &got, c, a), 2_800);
        assert!(sa.sends_to(&c.session));
        let frame = sa.seal(b"to b and c").unwrap();
        assert_eq!(opens(&mut sc, a, &frame).unwrap(), b"to b and c");
        assert_eq!(opens(&mut sb, a, &frame).unwrap(), b"to b and c");
        assert!(opens(&mut sd, a, &frame).is_none());
        assert_eq!(sa.next_deadline(), None);
    }

    #[test]
    fn a_leave_over_a_pending_epoch_not_all_hearers_have_seals_on_their_word_alone() {
        let (w, mut sa, mut sb, mut sc, mut sd, next) = three_hear_and_c_joins();
        let (a, b, c, d) = (&w[0], &w[1], &w[2], &w[3]);
        // b installs the pending epoch, but d leaves before b's word reaches a.
        let late_word = sb.on_host(deliver(&next, a, b), 1_200);
        let forced = sa.on_host(left(d), 2_400);
        let forced = keys_in(&forced).unwrap();
        sa.on_host(told(&mut sb, &late_word, b, a), 2_450);
        let got = sb.on_host(deliver(forced, a, b), 2_500);

        // b's word on the forced epoch is enough: a does not wait for c, nor for the deadline.
        sa.on_host(told(&mut sb, &got, b, a), 2_600);
        assert!(sa.sends_to(&b.session) && !sa.sends_to(&c.session));
        let frame = sa.seal(b"after d left").unwrap();
        assert_eq!(opens(&mut sb, a, &frame).unwrap(), b"after d left");
        assert!(
            opens(&mut sd, a, &frame).is_none(),
            "the leaver opens nothing"
        );

        // c never says it has the keys (an older client): it hears after the wait.
        assert_eq!(sa.next_deadline(), Some(2_400 + ACTIVATE_WITHIN_MS));
        sc.on_host(deliver(forced, a, c), 2_700);
        assert!(sa.on_time(2_399 + ACTIVATE_WITHIN_MS).is_empty());
        assert!(!sa.sends_to(&c.session));
        sa.on_time(2_400 + ACTIVATE_WITHIN_MS);
        assert!(sa.sends_to(&c.session));
        assert_eq!(sa.next_deadline(), None);
        let frame = sa.seal(b"to c").unwrap();
        assert_eq!(opens(&mut sc, a, &frame).unwrap(), b"to c");
    }

    #[test]
    fn a_joiner_that_leaves_before_its_epoch_seals_opens_nothing_after() {
        let ((a, ka), (b, kb), (c, kc)) = (who(1), who(2), who(3));
        let (mut sa, first) = join(&a, ka, &[&b], 0);
        let (mut sb, _) = join(&b, kb, &[&a], 0);
        let got = sb.on_host(deliver(keys_in(&first).unwrap(), &a, &b), 10);
        sa.on_host(told(&mut sb, &got, &b, &a), 20);
        // c joins, installs a's next epoch, and leaves before it seals; b had it too.
        let (mut sc, _) = join(&c, kc, &[&a, &b], 1_100);
        let joined = sa.on_host(HostInput::Joined(participant(&c)), 1_100);
        let next = keys_in(&joined).unwrap();
        let got = sb.on_host(deliver(next, &a, &b), 1_200);
        sa.on_host(told(&mut sb, &got, &b, &a), 1_300);
        sc.on_host(deliver(next, &a, &c), 1_200);
        let forced = sa.on_host(left(&c), 2_400);
        let forced = keys_in(&forced).unwrap();
        // The epoch c had never seals: what a seals now and later is closed to c.
        let frame = sa.seal(b"after c left").unwrap();
        assert!(
            opens(&mut sc, &a, &frame).is_none(),
            "the leaver opens nothing"
        );
        let got = sb.on_host(deliver(forced, &a, &b), 2_500);
        sa.on_host(told(&mut sb, &got, &b, &a), 2_600);
        let frame = sa.seal(b"to b").unwrap();
        assert_eq!(opens(&mut sb, &a, &frame).unwrap(), b"to b");
        assert!(opens(&mut sc, &a, &frame).is_none());
    }

    fn updated(w: &Who, f: impl FnOnce(&mut VoiceParticipant)) -> HostInput {
        let mut p = participant(w);
        p.key_package = None;
        p.member_public_key = None;
        f(&mut p);
        HostInput::Updated(p)
    }

    /// a and b, each keyed by the other and hearing.
    fn keyed_pair() -> (Who, Who, Stay, Stay) {
        let ((a, ka), (b, kb)) = (who(1), who(2));
        let (mut sa, a_acts) = join(&a, ka, &[&b], 0);
        let (mut sb, _) = join(&b, kb, &[], 0);
        let b_acts = sb.on_host(HostInput::Joined(participant(&a)), 0);
        let got = sb.on_host(deliver(keys_in(&a_acts).unwrap(), &a, &b), 10);
        sa.on_host(told(&mut sb, &got, &b, &a), 20);
        let got = sa.on_host(deliver(keys_in(&b_acts).unwrap(), &b, &a), 10);
        sb.on_host(told(&mut sa, &got, &a, &b), 20);
        assert!(sa.sends_to(&b.session) && sb.sends_to(&a.session));
        (a, b, sa, sb)
    }

    const SDP: &str = "v=0\r\na=candidate:1 1 udp 1 192.0.2.7 4242 typ relay\r\n";

    /// `data` as the host relays it to the stay, from `from`.
    fn relayed(from: &Who, data: Vec<u8>) -> HostInput {
        HostInput::Signal(VoiceSignal {
            from: from.id,
            voice_session: from.session,
            data: Opaque(data),
        })
    }

    fn signals(acts: &[Act]) -> Vec<(VoiceSessionId, Signal)> {
        acts.iter()
            .filter_map(|a| match a {
                Act::Signal(s, signal) => Some((*s, signal.clone())),
                _ => None,
            })
            .collect()
    }

    fn warned(acts: &[Act]) -> bool {
        acts.iter()
            .any(|a| matches!(a, Act::Event(VoiceEvent::Warning(_))))
    }

    #[test]
    fn signals_are_sealed_for_their_peer_and_nothing_else_is_taken() {
        let (a, b, mut sa, mut sb) = keyed_pair();
        let offer = Signal::Offer {
            sdp: SDP.into(),
            video: false,
        };
        let sealed = sa.seal_signal(&b.session, &offer).unwrap();
        // The host sees neither the SDP nor the address in it.
        assert!(!sealed.windows(9).any(|w| w == b"192.0.2.7"));
        assert!(!sealed.windows(3).any(|w| w == b"v=0"));
        let acts = sb.on_host(relayed(&a, sealed.clone()), 30);
        assert_eq!(signals(&acts), vec![(a.session, offer.clone())]);
        // The same signal again (a retry relayed twice) is dropped without a word.
        assert!(sb.on_host(relayed(&a, sealed.clone()), 31).is_empty());
        // A plain signal, as the host could forge it, is refused and goes nowhere.
        let acts = sb.on_host(relayed(&a, offer.encode().unwrap()), 32);
        assert!(signals(&acts).is_empty() && warned(&acts));
        // Nor does a's signal to b open when the host says b sent it to a.
        let acts = sa.on_host(relayed(&b, sealed), 33);
        assert!(signals(&acts).is_empty() && warned(&acts));
        // Nobody else's session can be sealed to.
        let stranger = VoiceSessionId::from_bytes([9; 16]);
        assert!(sa.seal_signal(&stranger, &offer).is_err());
    }

    #[test]
    fn an_early_signal_opens_once_its_sender_is_known_and_never_otherwise() {
        let ((a, ka), (b, kb), (c, kc)) = (who(1), who(2), who(3));
        let (mut sa, _) = join(&a, ka, &[], 0);
        // b joins and offers to a before a hears that b joined.
        let (mut sb, _) = join(&b, kb, &[&a], 10);
        let offer = Signal::Offer {
            sdp: SDP.into(),
            video: false,
        };
        let sealed = sb.seal_signal(&a.session, &offer).unwrap();
        let keyed = sb
            .seal_signal(&a.session, &Signal::Keyed { epoch: 0 })
            .unwrap();
        assert!(sa.on_host(relayed(&b, sealed), 20).is_empty(), "kept");
        assert!(sa.on_host(relayed(&b, keyed), 21).is_empty(), "kept");
        let acts = sa.on_host(HostInput::Joined(participant(&b)), 30);
        assert_eq!(signals(&acts), vec![(b.session, offer.clone())]);
        assert!(!warned(&acts));

        // c's signal comes early, but the host then lists c under another member key: c is
        // skipped and its signal never opens.
        let (mut sc, _) = join(&c, kc, &[&a], 40);
        let sealed = sc.seal_signal(&a.session, &offer).unwrap();
        assert!(sa.on_host(relayed(&c, sealed), 50).is_empty());
        let mut swapped = participant(&c);
        swapped.member_public_key = Some(SecretKey::generate().unwrap().public_key());
        let acts = sa.on_host(HostInput::Joined(swapped), 60);
        assert!(signals(&acts).is_empty());
    }

    #[test]
    fn a_deafened_peer_is_wrapped_nothing_and_gets_the_next_epoch_once_it_listens() {
        let ((a, ka), (b, kb)) = (who(1), who(2));
        let (mut sa, _) = join(&a, ka, &[], 0);
        // b joins deafened (as a hosted bot always does): a wraps it nothing and waits for
        // nothing, and its epoch seals at once.
        let mut deaf = participant(&b);
        deaf.self_deaf = true;
        let acts = sa.on_host(HostInput::Joined(deaf), 10);
        assert!(
            keys_in(&acts).is_none(),
            "nothing is wrapped to a deaf peer"
        );
        assert_eq!(sa.next_deadline(), None);
        assert!(!sa.sends_to(&b.session));

        // b undeafens: the next epoch is wrapped to it, and it hears once it has the keys.
        let (mut sb, _) = join(&b, kb, &[&a], 10);
        let acts = sa.on_host(updated(&b, |_| {}), 100);
        let body = keys_in(&acts).expect("an epoch for b").clone();
        assert_eq!(body.keys.len(), 1);
        let got = sb.on_host(deliver(&body, &a, &b), 200);
        sa.on_host(told(&mut sb, &got, &b, &a), 300);
        assert!(sa.sends_to(&b.session));
        let frame = sa.seal(b"to b").unwrap();
        assert_eq!(opens(&mut sb, &a, &frame).unwrap(), b"to b");

        // A moderator deafens b: no more frames, and the next epoch is closed to b (whose
        // client does not know it, so would play anything it could open).
        let acts = sa.on_host(updated(&b, |p| p.server_deaf = true), 400);
        assert!(!sa.sends_to(&b.session));
        assert!(keys_in(&acts).is_none(), "the only peer is deaf");
        let frame = sa.seal(b"not to b").unwrap();
        assert!(opens(&mut sb, &a, &frame).is_none());
        // Mute changes do not rekey.
        let acts = sa.on_host(updated(&b, |p| p.server_deaf = true), 500);
        assert!(
            !acts
                .iter()
                .any(|a| matches!(a, Act::Event(VoiceEvent::Rekeyed(_))))
        );
    }

    #[test]
    fn deafening_drops_a_peer_from_the_pending_epoch_without_waiting_for_it() {
        let ((a, ka), (b, kb), (c, _)) = (who(1), who(2), who(3));
        let (mut sa, _) = join(&a, ka, &[], 0);
        let (mut sb, _) = join(&b, kb, &[&a], 10);
        sa.on_host(HostInput::Joined(participant(&b)), 10);
        let pending = sa.on_host(HostInput::Joined(participant(&c)), 20);
        assert!(keys_in(&pending).is_none(), "waits for the pending epoch");
        // b deafens before it said it has the pending epoch: that epoch seals for nobody, and
        // the next one goes to c alone.
        let acts = sa.on_host(updated(&b, |p| p.self_deaf = true), 1_030);
        assert!(!sa.sends_to(&b.session));
        let next = keys_in(&acts).expect("the next epoch, for c");
        assert_eq!(next.keys.iter().map(|k| k.to).collect::<Vec<_>>(), [c.id]);
        // A Keyed from b for an epoch it was not wrapped does not make it hear.
        let keyed = Signal::Keyed { epoch: next.epoch };
        sa.on_host(
            HostInput::Signal(VoiceSignal {
                from: b.id,
                voice_session: b.session,
                data: Opaque(sb.seal_signal(&a.session, &keyed).unwrap()),
            }),
            1_040,
        );
        assert!(!sa.sends_to(&b.session));
        sa.on_time(1_030 + ACTIVATE_WITHIN_MS);
        assert!(!sa.sends_to(&b.session) && sa.sends_to(&c.session));
    }

    #[test]
    fn a_deaf_stay_installs_no_keys_and_a_bots_never_listens() {
        let ((a, ka), (b, kb)) = (who(1), who(2));
        let (mut sa, a_acts) = join(&a, ka, &[&b], 0);
        // a wrapped to b before it learned b is deaf; b's stay is a bot's that never listens.
        let mut participants = vec![participant(&a), participant(&b)];
        participants[1].self_deaf = true;
        let joined = Joined {
            channel_id: CH,
            voice_session: b.session,
            participants,
            ice_servers: Vec::new(),
            ice_policy: IcePolicy::Relay,
            mesh_max: 8,
            bitrate: 64_000,
        };
        let mut sb = Stay::new(b.id, &joined, kb, false, false, true);
        sb.begin(&joined, 0);
        let got = sb.on_host(deliver(keys_in(&a_acts).unwrap(), &a, &b), 10);
        assert!(got.is_empty(), "nothing installed, nothing said: {got:?}");
        // Told to listen, it does not; and what a seals stays closed to it.
        sb.set_self(None, Some(false));
        assert!(sb.deafened());
        sa.on_time(ACTIVATE_WITHIN_MS);
        let frame = sa.seal(b"music request").unwrap();
        assert!(
            sb.keys.open(&a.session, &frame).is_err(),
            "no key installed"
        );
    }

    #[test]
    fn a_server_muted_or_speechless_peer_is_not_played() {
        let (a, b, mut sa, mut sb) = keyed_pair();
        let frame = sb.seal(b"one").unwrap();
        assert_eq!(opens(&mut sa, &b, &frame).unwrap(), b"one");
        sa.on_host(updated(&b, |p| p.server_mute = true), 30);
        assert!(!sa.plays(&b.session));
        assert!(opens(&mut sa, &b, &sb.seal(b"two").unwrap()).is_none());
        sa.on_host(updated(&b, |p| p.can_speak = false), 40);
        assert!(opens(&mut sa, &b, &sb.seal(b"three").unwrap()).is_none());
        sa.on_host(updated(&b, |_| {}), 50);
        assert_eq!(
            opens(&mut sa, &b, &sb.seal(b"four").unwrap()).unwrap(),
            b"four"
        );
        assert!(sa.plays(&b.session));
        let _ = a;
    }

    #[test]
    fn a_changed_key_is_reported_with_its_member_and_nothing_else_names_one() {
        let member = MemberId::from_bytes([2; 16]);
        assert!(matches!(
            refusal(member, AddError::KeyChanged),
            VoiceEvent::KeyChanged { member: m } if m == member
        ));
        for e in [
            AddError::Missing,
            AddError::Refused(VoiceError::Replay),
            AddError::Unpinned("disk full".into()),
        ] {
            assert!(matches!(refusal(member, e), VoiceEvent::Warning(_)));
        }
    }

    #[test]
    fn a_stay_encodes_at_its_channels_bitrate_and_hears_each_change_once() {
        let (a, ka) = who(1);
        let (mut sa, _) = join(&a, ka, &[], 0);
        assert_eq!(sa.bitrate(), 64_000, "what voice.join said");
        let acts = sa.on_host(HostInput::Bitrate(CH, 96_000), 10);
        assert!(matches!(
            acts[..],
            [
                Act::Bitrate(96_000),
                Act::Event(VoiceEvent::BitrateChanged(96_000))
            ]
        ));
        assert_eq!(sa.bitrate(), 96_000);
        // Another setting of the channel changed: the same bitrate is nothing new.
        assert!(sa.on_host(HostInput::Bitrate(CH, 96_000), 20).is_empty());
        // Another voice channel's bitrate is not this stay's.
        let other = ChannelId::from_bytes([3; 16]);
        assert!(sa.on_host(HostInput::Bitrate(other, 8_000), 30).is_empty());
        assert_eq!(sa.bitrate(), 96_000);
    }

    mod recover;
    mod video;
}
