//! One stay's media keys (ADR-0018): this member's key package, every peer's verified one, the
//! epochs sent through `voice.keys`, SFrame sealing and opening, and the sealed signals of
//! `voice.signal`.
//!
//! Peers are known by the host's voice session (the id on the wire); the key packages carry
//! their own, which [`GroupKeys`] keys its peers by. A peer is only added with the member key
//! the host listed for it, and its key package must verify under that key. The host could list
//! a key of its own, so that key must also be the one first seen for the member (see
//! [`crate::pins`]): a different one is refused, and nothing is wrapped to it.

use std::collections::BTreeMap;

use zaun_community_protocol::command::object::{Opaque, VoiceParticipant};
use zaun_community_protocol::command::voice::{KeyFor, Keys as KeysBody};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::voice::{
    GroupKeys, SUITE_V1, VoiceError, VoiceSessionId as KeySession,
};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, VoiceSessionId};
use zeroize::Zeroizing;

use crate::pins::{self, Pins, Seen};

/// SFrame metadata every frame is bound to: empty (the KID already names sender and epoch).
const METADATA: &[u8] = &[];

/// Why a peer could not be added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AddError {
    /// The host sent no key package or no member key for it.
    Missing,
    /// The key package did not verify under the listed member key (or collided).
    Refused(VoiceError),
    /// The listed member key is not the one first seen for this member.
    KeyChanged,
    /// The key was seen for the first time and its pin could not be saved.
    Unpinned(String),
}

struct Peer {
    member: MemberId,
    keys: KeySession,
}

/// One epoch's `voice.keys` as sent: the signed sender keys and each recipient's wrapped key
/// with the key-package session it was wrapped for. Kept so a peer that lost it can be sent its own entry
/// again ([`StayKeys::resend`]): the sender keys are signed over every wrapped key, so the
/// entry is resent as it was, never wrapped anew.
#[derive(Clone)]
struct Sent {
    epoch: u32,
    sender_keys: Opaque,
    keys: Vec<(KeySession, KeyFor)>,
}

/// The key state of one stay in a voice channel.
pub(crate) struct StayKeys {
    group: GroupKeys,
    member_key: SecretKey,
    me: MemberId,
    peers: BTreeMap<VoiceSessionId, Peer>,
    pins: Box<dyn Pins>,
    /// The epoch that seals, as sent (none when it went to nobody).
    sealing: Option<Sent>,
    /// The newest epoch, made and not sealing yet.
    pending: Option<Sent>,
}

impl StayKeys {
    /// A fresh X-Wing key pair and key package for `me` in `channel`, signed with
    /// `member_key`; peers' keys are checked against `pins`.
    pub(crate) fn new(
        member_key: SecretKey,
        community: CommunityId,
        channel: ChannelId,
        me: MemberId,
        now_ms: u64,
        pins: Box<dyn Pins>,
    ) -> Result<Self, VoiceError> {
        let group = GroupKeys::new(&member_key, community, channel, me, SUITE_V1, now_ms)?;
        Ok(Self {
            group,
            member_key,
            me,
            peers: BTreeMap::new(),
            pins,
            sealing: None,
            pending: None,
        })
    }

    /// The signed key package, as `voice.join` sends it.
    pub(crate) fn key_package(&self) -> Vec<u8> {
        self.group.key_package().to_wire()
    }

    /// Verifies and adds a participant. Returns `Ok(false)` for this member itself and for a
    /// peer already known under the same voice session.
    ///
    /// The member key must match the member's pin. On first sight it is pinned once the key
    /// package verified under it, and the pin is saved before the peer is added.
    pub(crate) fn add(&mut self, p: &VoiceParticipant) -> Result<bool, AddError> {
        if p.member_id == self.me || self.peers.contains_key(&p.voice_session) {
            return Ok(false);
        }
        let (Some(package), Some(key)) = (&p.key_package, &p.member_public_key) else {
            return Err(AddError::Missing);
        };
        let hash = pins::key_hash(key);
        let pinned = self.pins.pinned(&p.member_id);
        if pinned.is_some_and(|h| h != hash) {
            return Err(AddError::KeyChanged);
        }
        let keys = self
            .group
            .add_peer(p.member_id, key, package.as_bytes())
            .map_err(AddError::Refused)?;
        if pinned.is_none() {
            let refused = match self.pins.pin(p.member_id, hash) {
                Ok(Seen::New | Seen::Same) => None,
                Ok(Seen::Changed) => Some(AddError::KeyChanged),
                Err(e) => Some(AddError::Unpinned(e)),
            };
            if let Some(e) = refused {
                // Added a moment ago and never rekeyed for: nothing was wrapped to it.
                self.group.remove_peer(&keys);
                return Err(e);
            }
        }
        self.peers.insert(
            p.voice_session,
            Peer {
                member: p.member_id,
                keys,
            },
        );
        Ok(true)
    }

    /// Forgets a peer by its host voice session; its keys go with it.
    pub(crate) fn remove(&mut self, session: &VoiceSessionId) -> Option<MemberId> {
        let peer = self.peers.remove(session)?;
        self.group.remove_peer(&peer.keys);
        Some(peer.member)
    }

    /// Whether `session`'s peer gets this member's later epochs (see
    /// [`GroupKeys::set_listening`]); returns whether that changed.
    pub(crate) fn set_listening(&mut self, session: &VoiceSessionId, listens: bool) -> bool {
        match self.peers.get(session) {
            Some(p) => self.group.set_listening(&p.keys, listens),
            None => false,
        }
    }

    /// The member of a peer's voice session.
    #[cfg(test)]
    pub(crate) fn member(&self, session: &VoiceSessionId) -> Option<MemberId> {
        self.peers.get(session).map(|p| p.member)
    }

    /// Whether the peer set changed since the last rekey.
    pub(crate) fn needs_rekey(&self) -> bool {
        self.group.needs_rekey()
    }

    /// Makes the next epoch. Returns the `voice.keys` body, or `None` when there is nobody to
    /// send it to (the key still seals once activated). The new key seals only after
    /// [`Self::activate`], so peers have time to install it.
    pub(crate) fn rekey(&mut self, now_ms: u64) -> Result<(u32, Option<KeysBody>), VoiceError> {
        let r = self.group.rekey(&self.member_key, now_ms)?;
        let keys: Vec<(KeySession, KeyFor)> = r
            .targets
            .iter()
            .map(|t| {
                let entry = KeyFor {
                    to: t.member_id,
                    wrapped: Opaque(t.wrapped.as_bytes().to_vec()),
                };
                (t.voice_session, entry)
            })
            .collect();
        let sent = (!keys.is_empty()).then_some(Sent {
            epoch: r.epoch,
            sender_keys: Opaque(r.sender_keys),
            keys,
        });
        let body = sent.as_ref().map(|s| KeysBody {
            epoch: s.epoch,
            sender_keys: s.sender_keys.clone(),
            keys: s.keys.iter().map(|(_, k)| k.clone()).collect(),
        });
        self.pending = sent;
        Ok((r.epoch, body))
    }

    /// Starts sealing with the newest epoch.
    pub(crate) fn activate(&mut self) -> bool {
        let activated = self.group.activate();
        if activated {
            self.sealing = self.pending.take();
        }
        activated
    }

    /// The sealing epoch's `voice.keys` again, with `session`'s entry alone, for a peer that
    /// asked for it (`voice.keys.request`): `None` when that epoch was not wrapped to it
    /// (it joined or undeafened since, and the next epoch is on its way).
    pub(crate) fn resend(&self, session: &VoiceSessionId) -> Option<KeysBody> {
        let sent = self.sealing.as_ref()?;
        let peer = self.peers.get(session)?;
        let (_, entry) = sent.keys.iter().find(|(s, _)| *s == peer.keys)?;
        Some(KeysBody {
            epoch: sent.epoch,
            sender_keys: sent.sender_keys.clone(),
            keys: vec![entry.clone()],
        })
    }

    /// Installs a peer's epoch from its `voice.keys` event.
    pub(crate) fn accept(
        &mut self,
        from: &VoiceSessionId,
        sender_keys: &[u8],
        wrapped: &[u8],
    ) -> Result<u32, VoiceError> {
        let peer = self.peers.get(from).ok_or(VoiceError::UnknownPeer)?;
        self.group
            .accept_sender_keys(&peer.keys, sender_keys, wrapped)
    }

    /// Seals a signal for the peer of `to` (`voice.signal` `data`), signed with the member key.
    pub(crate) fn seal_signal(
        &mut self,
        to: &VoiceSessionId,
        payload: &[u8],
    ) -> Result<Vec<u8>, VoiceError> {
        let peer = self.peers.get(to).ok_or(VoiceError::UnknownPeer)?;
        self.group
            .seal_signal(&self.member_key, &peer.keys, payload)
    }

    /// Opens a signal the host relayed from `from`'s stay; a replay is [`VoiceError::Replay`].
    pub(crate) fn open_signal(
        &mut self,
        from: &VoiceSessionId,
        wire: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, VoiceError> {
        let peer = self.peers.get(from).ok_or(VoiceError::UnknownPeer)?;
        self.group.open_signal(&peer.keys, wire)
    }

    /// Seals one of this member's frames.
    pub(crate) fn seal(&mut self, frame: &[u8]) -> Result<Vec<u8>, VoiceError> {
        self.group.seal(METADATA, frame)
    }

    /// Seals one of this member's frames bound to `metadata` (a video frame's kind and clear
    /// byte, [`super::video`]); it opens only with the same metadata.
    pub(crate) fn seal_bound(
        &mut self,
        metadata: &[u8],
        frame: &[u8],
    ) -> Result<Vec<u8>, VoiceError> {
        self.group.seal(metadata, frame)
    }

    /// Opens a frame sealed with [`Self::seal_bound`] that arrived on `from`'s connection.
    pub(crate) fn open_bound(
        &mut self,
        from: &VoiceSessionId,
        metadata: &[u8],
        frame: &[u8],
    ) -> Result<Vec<u8>, VoiceError> {
        let peer = self.peers.get(from).ok_or(VoiceError::UnknownPeer)?;
        self.group.open_from(&peer.keys, metadata, frame)
    }

    /// Opens a frame that arrived on `from`'s connection; another peer's key is refused.
    pub(crate) fn open(
        &mut self,
        from: &VoiceSessionId,
        frame: &[u8],
    ) -> Result<Vec<u8>, VoiceError> {
        let peer = self.peers.get(from).ok_or(VoiceError::UnknownPeer)?;
        self.group.open_from(&peer.keys, METADATA, frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::tests::Memory;
    use zaun_community_protocol::keys::PublicKey;

    struct Who {
        key: SecretKey,
        id: MemberId,
        session: VoiceSessionId,
    }

    fn who(n: u8) -> Who {
        Who {
            key: SecretKey::generate().unwrap(),
            id: MemberId::from_bytes([n; 16]),
            session: VoiceSessionId::from_bytes([n; 16]),
        }
    }

    const C: CommunityId = CommunityId::from_bytes([1; 32]);
    const CH: ChannelId = ChannelId::from_bytes([2; 16]);

    fn stay(w: &Who) -> StayKeys {
        stay_with(w, &Memory::default())
    }

    fn stay_with(w: &Who, pins: &Memory) -> StayKeys {
        StayKeys::new(w.key.clone(), C, CH, w.id, 1_000, Box::new(pins.clone())).unwrap()
    }

    fn participant(w: &Who, s: &StayKeys, key: Option<PublicKey>) -> VoiceParticipant {
        VoiceParticipant {
            member_id: w.id,
            voice_session: w.session,
            key_package: Some(Opaque(s.key_package())),
            member_public_key: key,
            self_mute: false,
            self_deaf: false,
            server_mute: false,
            server_deaf: false,
            can_speak: true,
            self_video: false,
            self_stream: false,
        }
    }

    /// `from` rekeys and every peer in `to` installs it; then `from` activates.
    fn rekey(from: &mut StayKeys, from_who: &Who, to: &mut [(&Who, &mut StayKeys)]) -> u32 {
        let (epoch, body) = from.rekey(2_000).unwrap();
        if let Some(body) = body {
            for (w, s) in to.iter_mut() {
                let mine = body.keys.iter().find(|k| k.to == w.id).unwrap();
                s.accept(
                    &from_who.session,
                    body.sender_keys.as_bytes(),
                    mine.wrapped.as_bytes(),
                )
                .unwrap();
            }
        }
        assert!(from.activate());
        epoch
    }

    #[test]
    fn a_key_package_must_verify_under_the_listed_member_key() {
        let (a, b, c) = (who(1), who(2), who(3));
        let (mut sa, sb) = (stay(&a), stay(&b));
        // Without a member key, or under someone else's, the package is refused.
        assert_eq!(sa.add(&participant(&b, &sb, None)), Err(AddError::Missing));
        assert!(matches!(
            sa.add(&participant(&b, &sb, Some(c.key.public_key()))),
            Err(AddError::Refused(_))
        ));
        // A package claiming another member id is refused too.
        let mut forged = participant(&b, &sb, Some(b.key.public_key()));
        forged.member_id = c.id;
        assert!(sa.add(&forged).is_err());
        // The right key adds it once; self is never a peer.
        assert_eq!(
            sa.add(&participant(&b, &sb, Some(b.key.public_key()))),
            Ok(true)
        );
        assert_eq!(
            sa.add(&participant(&b, &sb, Some(b.key.public_key()))),
            Ok(false)
        );
        assert_eq!(
            sa.add(&participant(&a, &sa, Some(a.key.public_key()))),
            Ok(false)
        );
        assert_eq!(sa.member(&b.session), Some(b.id));
    }

    /// `w` again in a new stay: a new voice session and key package, under `key`.
    fn rejoin(w: &Who, n: u8, key: SecretKey) -> (Who, StayKeys) {
        let again = Who {
            key,
            id: w.id,
            session: VoiceSessionId::from_bytes([n; 16]),
        };
        let s = stay(&again);
        (again, s)
    }

    #[test]
    fn a_member_key_is_pinned_on_first_sight_and_only_once_its_package_verified() {
        let (a, b, c) = (who(1), who(2), who(3));
        let pins = Memory::default();
        let (mut sa, sb) = (stay_with(&a, &pins), stay(&b));
        // A package that does not verify under the listed key pins nothing.
        assert!(
            sa.add(&participant(&b, &sb, Some(c.key.public_key())))
                .is_err()
        );
        assert_eq!(pins.state().saves, 0);
        assert_eq!(
            sa.add(&participant(&b, &sb, Some(b.key.public_key()))),
            Ok(true)
        );
        let pinned = pins.state().map.get(&b.id).copied();
        assert_eq!(pinned, Some(pins::key_hash(&b.key.public_key())));
        assert_eq!(pins.state().saves, 1);
    }

    #[test]
    fn the_pinned_key_is_accepted_in_a_later_stay() {
        let (a, b) = (who(1), who(2));
        let pins = Memory::default();
        let (mut sa, sb) = (stay_with(&a, &pins), stay(&b));
        sa.add(&participant(&b, &sb, Some(b.key.public_key())))
            .unwrap();
        // b leaves and comes back under a new voice session; a's next stay shares the pins.
        let (b2, sb2) = rejoin(&b, 12, b.key.clone());
        let mut sa2 = stay_with(&a, &pins);
        assert_eq!(
            sa2.add(&participant(&b2, &sb2, Some(b.key.public_key()))),
            Ok(true)
        );
        assert_eq!(pins.state().saves, 1, "a repeat is not saved again");
    }

    #[test]
    fn a_different_key_for_a_pinned_member_is_refused_and_gets_no_keys() {
        let (a, b, c) = (who(1), who(2), who(3));
        let pins = Memory::default();
        let (mut sa, sb, sc) = (stay_with(&a, &pins), stay(&b), stay(&c));
        sa.add(&participant(&b, &sb, Some(b.key.public_key())))
            .unwrap();
        // A new stay where the host lists its own key and a package signed with it for b.
        let swapped = SecretKey::generate().unwrap();
        let (fake, sfake) = rejoin(&b, 12, swapped.clone());
        let mut sa2 = stay_with(&a, &pins);
        sa2.add(&participant(&c, &sc, Some(c.key.public_key())))
            .unwrap();
        assert_eq!(
            sa2.add(&participant(&fake, &sfake, Some(swapped.public_key()))),
            Err(AddError::KeyChanged)
        );
        assert_eq!(sa2.member(&fake.session), None);
        assert_eq!(
            pins.state().map.get(&b.id).copied(),
            Some(pins::key_hash(&b.key.public_key())),
            "the pin stays"
        );
        let (_, body) = sa2.rekey(2_000).unwrap();
        let to: Vec<MemberId> = body.unwrap().keys.iter().map(|k| k.to).collect();
        assert_eq!(to, vec![c.id]);
    }

    #[test]
    fn a_first_sight_whose_pin_could_not_be_saved_is_refused() {
        let (a, b) = (who(1), who(2));
        let pins = Memory::default();
        pins.state().fail = true;
        let (mut sa, sb) = (stay_with(&a, &pins), stay(&b));
        assert!(matches!(
            sa.add(&participant(&b, &sb, Some(b.key.public_key()))),
            Err(AddError::Unpinned(_))
        ));
        assert_eq!(sa.member(&b.session), None);
        assert!(pins.state().map.is_empty());
        let (_, body) = sa.rekey(2_000).unwrap();
        assert!(body.is_none(), "nothing is wrapped to it");
    }

    #[test]
    fn frames_open_after_a_rekey_and_a_leaver_cannot_open_new_ones() {
        let (a, b, c) = (who(1), who(2), who(3));
        let (mut sa, mut sb, mut sc) = (stay(&a), stay(&b), stay(&c));
        assert!(
            sa.add(&participant(&b, &sb, Some(b.key.public_key())))
                .unwrap()
        );
        assert!(
            sa.add(&participant(&c, &sc, Some(c.key.public_key())))
                .unwrap()
        );
        sb.add(&participant(&a, &sa, Some(a.key.public_key())))
            .unwrap();
        sc.add(&participant(&a, &sa, Some(a.key.public_key())))
            .unwrap();
        assert!(sa.needs_rekey());
        assert_eq!(sa.seal(b"early").unwrap_err(), VoiceError::NoSenderKey);
        let e0 = rekey(&mut sa, &a, &mut [(&b, &mut sb), (&c, &mut sc)]);
        assert!(!sa.needs_rekey());
        let frame = sa.seal(b"opus 1").unwrap();
        assert_eq!(sb.open(&a.session, &frame).unwrap(), b"opus 1");
        assert_eq!(sc.open(&a.session, &frame).unwrap(), b"opus 1");
        // A frame claimed to come from another peer is refused.
        assert!(sb.open(&c.session, &frame).is_err());

        // c leaves: a rekeys without it, and c cannot open what a seals after activating.
        assert_eq!(sa.remove(&c.session), Some(c.id));
        assert!(sa.needs_rekey());
        let e1 = rekey(&mut sa, &a, &mut [(&b, &mut sb)]);
        assert!(e1 > e0);
        let frame = sa.seal(b"opus 2").unwrap();
        assert_eq!(sb.open(&a.session, &frame).unwrap(), b"opus 2");
        assert_eq!(
            sc.open(&a.session, &frame).unwrap_err(),
            VoiceError::UnknownKid
        );
    }

    #[test]
    fn the_sealing_epoch_is_resent_as_sent_and_only_to_its_recipients() {
        let (a, b, c) = (who(1), who(2), who(3));
        let (mut sa, mut sb, sc) = (stay(&a), stay(&b), stay(&c));
        sa.add(&participant(&b, &sb, Some(b.key.public_key())))
            .unwrap();
        sb.add(&participant(&a, &sa, Some(a.key.public_key())))
            .unwrap();
        let (_, first) = sa.rekey(2_000).unwrap();
        let first = first.unwrap();
        assert!(sa.resend(&b.session).is_none(), "not sealing yet");
        assert!(sa.activate());
        // b lost it: the resend is the same signed message and b's own entry, and opens.
        let again = sa.resend(&b.session).unwrap();
        assert_eq!(again, first);
        sb.accept(
            &a.session,
            again.sender_keys.as_bytes(),
            again.keys[0].wrapped.as_bytes(),
        )
        .unwrap();
        let frame = sa.seal(b"again").unwrap();
        assert_eq!(sb.open(&a.session, &frame).unwrap(), b"again");
        // c joined after it was made: nothing to resend to c until the next epoch.
        sa.add(&participant(&c, &sc, Some(c.key.public_key())))
            .unwrap();
        assert!(sa.resend(&c.session).is_none());
    }

    #[test]
    fn a_joiner_gets_the_next_epoch_and_alone_nothing_is_sent() {
        let (a, b) = (who(1), who(2));
        let (mut sa, mut sb) = (stay(&a), stay(&b));
        // Alone: the epoch exists but there is no `voice.keys` to send.
        let (_, body) = sa.rekey(1_500).unwrap();
        assert!(body.is_none());
        assert!(sa.activate());
        let before = sa.seal(b"to nobody").unwrap();
        // b joins: a must rekey, and b reads only frames of the new epoch.
        sa.add(&participant(&b, &sb, Some(b.key.public_key())))
            .unwrap();
        sb.add(&participant(&a, &sa, Some(a.key.public_key())))
            .unwrap();
        assert!(sa.needs_rekey());
        rekey(&mut sa, &a, &mut [(&b, &mut sb)]);
        assert_eq!(
            sb.open(&a.session, &before).unwrap_err(),
            VoiceError::UnknownKid
        );
        let after = sa.seal(b"hello").unwrap();
        assert_eq!(sb.open(&a.session, &after).unwrap(), b"hello");
        // Replays are refused.
        assert_eq!(sb.open(&a.session, &after).unwrap_err(), VoiceError::Replay);
    }
}
