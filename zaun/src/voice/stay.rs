//! One stay in a voice channel without its transport: the roster and its keys, who offers a
//! connection to whom, a peer's signals that come before it, rekeying and the wait before a
//! new key seals, mute and deafen, and sealing and opening frames.
//!
//! It answers each input with [`Act`]s for the transport to carry out: str0m over UDP in the
//! native build, the browser's WebRTC in WebAssembly. Time is wall milliseconds, given in.

use std::collections::BTreeMap;

use zaun_community_protocol::command::object::VoiceParticipant;
use zaun_community_protocol::command::voice::{Joined, Keys as KeysBody};
use zaun_community_protocol::event::{VoiceKeys, VoiceLeft, VoiceLeftReason, VoiceSignal};
use zaun_community_protocol::ids::{ChannelId, MemberId, VoiceSessionId};

use super::keys::{AddError, StayKeys};
use super::signal::Signal;

/// How long a new epoch waits before sealing, so peers can install it first (RFC 9605
/// §4.4.1): the host relays keys in about a tenth of a second.
pub(crate) const ACTIVATE_AFTER_MS: u64 = 400;
/// Signals kept for a voice session not yet known (it joins in the same breath).
const EARLY_SIGNALS: usize = 8;
/// Voice sessions whose early signals are kept.
const EARLY_SESSIONS: usize = 16;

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
    /// A peer's signal, for the connection that `Open` made.
    Signal(VoiceSessionId, Signal),
    /// Publish this member's new keys (`voice.keys`).
    Keys(KeysBody),
    /// Tell the application.
    Event(VoiceEvent),
    /// The stay is over; tell the application and stop.
    End(VoiceEvent),
}

pub(crate) struct Stay {
    me: MemberId,
    my_session: VoiceSessionId,
    keys: StayKeys,
    peers: BTreeMap<VoiceSessionId, MemberId>,
    early: BTreeMap<VoiceSessionId, Vec<Signal>>,
    self_mute: bool,
    self_deaf: bool,
    server_mute: bool,
    server_deaf: bool,
    can_speak: bool,
    /// Wall ms at which the new epoch starts sealing.
    activate_at: Option<u64>,
}

impl Stay {
    pub(crate) fn new(
        me: MemberId,
        joined: &Joined,
        keys: StayKeys,
        self_mute: bool,
        self_deaf: bool,
    ) -> Self {
        let mine = joined.participants.iter().find(|p| p.member_id == me);
        Self {
            me,
            my_session: joined.voice_session,
            keys,
            peers: BTreeMap::new(),
            early: BTreeMap::new(),
            self_mute,
            self_deaf,
            server_mute: mine.is_some_and(|p| p.server_mute),
            server_deaf: mine.is_some_and(|p| p.server_deaf),
            can_speak: mine.is_none_or(|p| p.can_speak),
            activate_at: None,
        }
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
        self.rekey(wall, &mut acts);
        acts
    }

    pub(crate) fn on_host(&mut self, input: HostInput, wall: u64) -> Vec<Act> {
        let mut acts = Vec::new();
        match input {
            HostInput::Gone => acts.push(Act::End(VoiceEvent::Ended {
                reason: None,
                moved_to: None,
            })),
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
                    for s in self.early.remove(&p.voice_session).unwrap_or_default() {
                        acts.push(Act::Signal(p.voice_session, s));
                    }
                    self.rekey(wall, &mut acts);
                }
                acts.push(Act::Event(VoiceEvent::Joined(public(p))));
            }
            HostInput::Updated(p) => {
                if p.member_id == self.me {
                    self.server_mute = p.server_mute;
                    self.server_deaf = p.server_deaf;
                    self.can_speak = p.can_speak;
                }
                acts.push(Act::Event(VoiceEvent::Updated(public(p))));
            }
            HostInput::Left(l) => {
                if self.peers.remove(&l.voice_session).is_some() {
                    acts.push(Act::Close(l.voice_session));
                }
                self.early.remove(&l.voice_session);
                if self.keys.remove(&l.voice_session).is_some() {
                    self.rekey(wall, &mut acts);
                }
                acts.push(Act::Event(VoiceEvent::Left {
                    member: l.member_id,
                    reason: l.reason,
                }));
            }
            HostInput::Signal(s) => match Signal::decode(s.data.as_bytes()) {
                Some(signal) if self.peers.contains_key(&s.voice_session) => {
                    acts.push(Act::Signal(s.voice_session, signal));
                }
                Some(signal) => self.keep_early(s.voice_session, signal),
                None => acts.push(warning("a signal did not decode")),
            },
            HostInput::Keys(k) => {
                if let Err(e) = self.keys.accept(
                    &k.voice_session,
                    k.sender_keys.as_bytes(),
                    k.wrapped.as_bytes(),
                ) {
                    acts.push(Act::Event(VoiceEvent::Warning(format!(
                        "a participant's keys were refused ({e})"
                    ))));
                }
            }
        }
        acts
    }

    /// A new epoch starts sealing once its wait is over.
    pub(crate) fn on_time(&mut self, wall: u64) {
        if self.activate_at.is_some_and(|a| a <= wall) {
            self.keys.activate();
            self.activate_at = None;
        }
    }

    /// When [`on_time`](Self::on_time) has something to do.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(dead_code, reason = "the browser stay runs on the client's tick")
    )]
    pub(crate) const fn next_deadline(&self) -> Option<u64> {
        self.activate_at
    }

    pub(crate) fn set_self(&mut self, mute: Option<bool>, deaf: Option<bool>) {
        self.self_mute = mute.unwrap_or(self.self_mute);
        self.self_deaf = deaf.unwrap_or(self.self_deaf);
    }

    /// `frame` sealed for every peer; `None` while muted or before the first epoch is active.
    pub(crate) fn seal(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        if !self.can_send() {
            return None;
        }
        self.keys.seal(frame).ok()
    }

    /// A frame from `session`, opened, and who sent it; `None` while deafened, or for a frame
    /// that does not open.
    pub(crate) fn open(
        &mut self,
        session: &VoiceSessionId,
        data: &[u8],
    ) -> Option<(MemberId, Vec<u8>)> {
        if self.deafened() {
            return None;
        }
        let member = *self.peers.get(session)?;
        self.keys.open(session, data).ok().map(|f| (member, f))
    }

    /// Whom `session` belongs to, while it is a peer.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        allow(dead_code, reason = "the browser transport's; str0m keeps its own")
    )]
    pub(crate) fn member(&self, session: &VoiceSessionId) -> Option<MemberId> {
        self.peers.get(session).copied()
    }

    fn add_peer(&mut self, p: &VoiceParticipant, acts: &mut Vec<Act>) -> bool {
        match self.keys.add(p) {
            Ok(true) => {
                self.peers.insert(p.voice_session, p.member_id);
                true
            }
            Ok(false) => false,
            Err(e) => {
                acts.push(Act::Event(refusal(p.member_id, e)));
                false
            }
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

    fn rekey(&mut self, wall: u64, acts: &mut Vec<Act>) {
        if !self.keys.needs_rekey() {
            return;
        }
        match self.keys.rekey(wall) {
            Ok((epoch, body)) => {
                match body {
                    Some(body) => {
                        acts.push(Act::Keys(body));
                        self.activate_at = Some(wall + ACTIVATE_AFTER_MS);
                    }
                    None => {
                        self.keys.activate();
                        self.activate_at = None;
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
