//! One stay's media keys (ADR-0018): this member's key package, every peer's verified one, the
//! epochs sent through `voice.keys`, and SFrame sealing and opening.
//!
//! Peers are known by the host's voice session (the id on the wire); the key packages carry
//! their own, which [`GroupKeys`] keys its peers by. A peer is only added with the member key
//! the host listed for it, and its key package must verify under that key.

use std::collections::BTreeMap;

use zaun_community_protocol::command::object::{Opaque, VoiceParticipant};
use zaun_community_protocol::command::voice::{KeyFor, Keys as KeysBody};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::voice::{
    GroupKeys, SUITE_V1, VoiceError, VoiceSessionId as KeySession,
};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, VoiceSessionId};

/// SFrame metadata every frame is bound to: empty (the KID already names sender and epoch).
const METADATA: &[u8] = &[];

/// Why a peer could not be added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AddError {
    /// The host sent no key package or no member key for it.
    Missing,
    /// The key package did not verify under the listed member key (or collided).
    Refused(VoiceError),
}

struct Peer {
    member: MemberId,
    keys: KeySession,
}

/// The key state of one stay in a voice channel.
pub(crate) struct StayKeys {
    group: GroupKeys,
    member_key: SecretKey,
    me: MemberId,
    peers: BTreeMap<VoiceSessionId, Peer>,
}

impl StayKeys {
    /// A fresh X-Wing key pair and key package for `me` in `channel`, signed with
    /// `member_key`.
    pub(crate) fn new(
        member_key: SecretKey,
        community: CommunityId,
        channel: ChannelId,
        me: MemberId,
        now_ms: u64,
    ) -> Result<Self, VoiceError> {
        let group = GroupKeys::new(&member_key, community, channel, me, SUITE_V1, now_ms)?;
        Ok(Self {
            group,
            member_key,
            me,
            peers: BTreeMap::new(),
        })
    }

    /// The signed key package, as `voice.join` sends it.
    pub(crate) fn key_package(&self) -> Vec<u8> {
        self.group.key_package().to_wire()
    }

    /// Verifies and adds a participant. Returns `Ok(false)` for this member itself and for a
    /// peer already known under the same voice session.
    pub(crate) fn add(&mut self, p: &VoiceParticipant) -> Result<bool, AddError> {
        if p.member_id == self.me || self.peers.contains_key(&p.voice_session) {
            return Ok(false);
        }
        let (Some(package), Some(key)) = (&p.key_package, &p.member_public_key) else {
            return Err(AddError::Missing);
        };
        let keys = self
            .group
            .add_peer(p.member_id, key, package.as_bytes())
            .map_err(AddError::Refused)?;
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
        let keys: Vec<KeyFor> = r
            .targets
            .iter()
            .map(|t| KeyFor {
                to: t.member_id,
                wrapped: Opaque(t.wrapped.as_bytes().to_vec()),
            })
            .collect();
        let body = (!keys.is_empty()).then(|| KeysBody {
            epoch: u64::from(r.epoch),
            sender_keys: Opaque(r.sender_keys),
            keys,
        });
        Ok((r.epoch, body))
    }

    /// Starts sealing with the newest epoch.
    pub(crate) fn activate(&mut self) -> bool {
        self.group.activate()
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

    /// Seals one of this member's frames.
    pub(crate) fn seal(&mut self, frame: &[u8]) -> Result<Vec<u8>, VoiceError> {
        self.group.seal(METADATA, frame)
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
        StayKeys::new(w.key.clone(), C, CH, w.id, 1_000).unwrap()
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
