//! Direct messages between people (zaun-community ADR-0025): SimpleX contacts made through a
//! community's request, or through a SimpleX link, and the request's cryptography.
//!
//! A contact is an ordinary SimpleX friend of the client underneath, so any SimpleX chat
//! client talks with it. Zaun marks the ones it made with a local label (`Persona::label`,
//! never sent), which says where the contact came from and keeps it apart from the
//! connections to community hosts.
//!
//! The request flow: the requester makes a one-time X-Wing key, signs the request with its
//! member key and keeps the key's seed (with the profile it will connect by) in its store until
//! the request is answered. The recipient checks the signature against the requester's key as
//! this client first saw it, makes a one-time invitation by a profile for that contact only,
//! seals it to the request's key and signs it. The requester checks that signature, opens the
//! link and joins it. The host relays both and can neither read nor use the link.

use serde::{Deserialize, Serialize};
use simplex_client::types::model::Persona;
use zaun_community_protocol::b64;
use zaun_community_protocol::command::dm_request::DmRequest;
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::crypto::dm_link::{DmRequestKey, DmRoute};
use zaun_community_protocol::ids::{CommunityId, MemberId};
use zaun_community_protocol::keys::PublicKey;

use crate::error::{Error, Result};
use crate::pins::{PinMap, Seen, key_hash, seen};

/// What every label of a contact Zaun made starts with.
pub const LABEL_PREFIX: &str = "zaun:";
/// The label of a contact made through a one-time link (made or opened).
pub const LINK_LABEL: &str = "zaun:link";
/// The label of a contact accepted through the user's SimpleX address.
pub const ADDRESS_LABEL: &str = "zaun:address";
/// The minimum signature suite (suite 1 is the only one).
const MIN_SUITE: u8 = 1;

/// Where a contact came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ContactOrigin {
    /// A request in `community`, with `member` there.
    Request {
        /// The community.
        community: CommunityId,
        /// The other person's member id there.
        member: MemberId,
    },
    /// A one-time link.
    Link,
    /// A request through the user's SimpleX address.
    Address,
}

impl ContactOrigin {
    /// The label a contact made this way carries.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Request { community, member } => format!(
                "{LABEL_PREFIX}dm:{}:{}",
                b64::encode(community.as_bytes()),
                b64::encode(member.as_bytes())
            ),
            Self::Link => LINK_LABEL.to_owned(),
            Self::Address => ADDRESS_LABEL.to_owned(),
        }
    }

    /// The origin a label names; `None` for anything Zaun did not label.
    #[must_use]
    pub fn of_label(label: &str) -> Option<Self> {
        match label {
            LINK_LABEL => return Some(Self::Link),
            ADDRESS_LABEL => return Some(Self::Address),
            _ => {}
        }
        let rest = label.strip_prefix(LABEL_PREFIX)?.strip_prefix("dm:")?;
        let (c, m) = rest.split_once(':')?;
        Some(Self::Request {
            community: CommunityId::from_b64(c).ok()?,
            member: MemberId::from_b64(m).ok()?,
        })
    }
}

/// Whether a SimpleX friend is a contact Zaun made (not a community host's connection).
#[must_use]
pub fn is_contact(label: Option<&str>) -> bool {
    label.is_some_and(|l| l.starts_with(LABEL_PREFIX))
}

/// `persona` labelled for a contact from `origin`.
#[must_use]
pub fn labelled(mut persona: Persona, origin: ContactOrigin) -> Persona {
    persona.label = Some(origin.label());
    persona
}

/// What the requester keeps until its request is answered: the request key's seed and the
/// profile it will connect by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    /// The member asked.
    pub to: MemberId,
    /// The X-Wing seed, base64url.
    pub seed: String,
    /// The profile to connect by.
    pub persona: Persona,
}

/// A request about to be sent: its key and signature.
pub(crate) struct Prepared {
    pub key: DmRequestKey,
    pub sig: Vec<u8>,
}

/// Makes a request's key and signs it with the member key.
pub(crate) fn prepare(
    member_key: &SecretKey,
    community: CommunityId,
    me: MemberId,
    to: MemberId,
) -> Result<Prepared> {
    let key = DmRequestKey::generate().map_err(|e| Error::Protocol(e.to_string()))?;
    let route = DmRoute {
        community,
        from: me,
        to,
    };
    let sig = route
        .sign_request(member_key, key.public_key())
        .map_err(|e| Error::Protocol(e.to_string()))?;
    Ok(Prepared {
        key,
        sig: sig.as_bytes().to_vec(),
    })
}

/// Checks `key` (the host's word for `member`'s key) against what this client pinned.
/// `Ok(true)` when it was pinned already and matches, `Ok(false)` on first sight.
fn check_key(pins: &PinMap, member: MemberId, key: &[u8]) -> Result<(PublicKey, bool)> {
    let key = PublicKey::from_bytes(key)
        .map_err(|_| Error::Protocol("the member key does not parse".into()))?;
    match seen(pins, &member, &key_hash(&key)) {
        Seen::Same => Ok((key, true)),
        Seen::New => Ok((key, false)),
        Seen::Changed => Err(Error::Protocol(
            "the host gave another key for this member than the one this client saw first".into(),
        )),
    }
}

/// The recipient's checks on `request`: the requester's key against the pin, then its
/// signature. Returns whether the key was pinned already.
pub(crate) fn check_request(
    pins: &PinMap,
    community: CommunityId,
    request: &DmRequest,
) -> Result<bool> {
    let (key, known) = check_key(pins, request.from, request.from_key.as_bytes())?;
    DmRoute {
        community,
        from: request.from,
        to: request.to,
    }
    .verify_request(
        &key,
        request.kem_pk.as_bytes(),
        request.sig.as_bytes(),
        MIN_SUITE,
    )
    .map_err(|_| Error::Protocol("the request's signature does not verify".into()))?;
    Ok(known)
}

/// The recipient's answer: `link` sealed to the request's key and signed.
pub(crate) fn answer(
    member_key: &SecretKey,
    community: CommunityId,
    request: &DmRequest,
    link: &str,
) -> Result<Vec<u8>> {
    DmRoute {
        community,
        from: request.from,
        to: request.to,
    }
    .seal_link(member_key, request.kem_pk.as_bytes(), link)
    .map_err(|e| Error::Protocol(e.to_string()))
}

/// The requester opens the answer to its request: the recipient's key against the pin, its
/// signature, then the link.
pub(crate) fn open(
    pins: &PinMap,
    community: CommunityId,
    me: MemberId,
    kept: &Kept,
    to_key: &[u8],
    sealed: &[u8],
) -> Result<String> {
    let (key, _) = check_key(pins, kept.to, to_key)?;
    let seed: [u8; 32] = b64::decode(&kept.seed)
        .ok()
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| Error::Protocol("a kept request key does not read".into()))?;
    let request_key = DmRequestKey::from_seed(&seed).map_err(|e| Error::Protocol(e.to_string()))?;
    DmRoute {
        community,
        from: me,
        to: kept.to,
    }
    .open_link(&request_key, &key, sealed, MIN_SUITE)
    .map_err(|_| Error::Protocol("the answer does not open or is not the member's".into()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use zaun_community_protocol::command::object::Opaque;

    #[test]
    fn labels_round_trip_and_only_zauns_are_contacts() {
        let origin = ContactOrigin::Request {
            community: CommunityId::from_bytes([3; 32]),
            member: MemberId::from_bytes([4; 16]),
        };
        assert_eq!(ContactOrigin::of_label(&origin.label()), Some(origin));
        assert_eq!(
            ContactOrigin::of_label(LINK_LABEL),
            Some(ContactOrigin::Link)
        );
        assert!(is_contact(Some(&origin.label())));
        assert!(!is_contact(None));
        assert!(!is_contact(Some("other-app")));
        assert_eq!(ContactOrigin::of_label("zaun:dm:bad"), None);
    }

    #[test]
    fn a_request_is_answered_and_opened_against_the_pins() {
        let c = CommunityId::from_bytes([9; 32]);
        let (a, b) = (MemberId::from_bytes([1; 16]), MemberId::from_bytes([2; 16]));
        let (ka, kb) = (
            SecretKey::generate().unwrap(),
            SecretKey::generate().unwrap(),
        );
        let p = prepare(&ka, c, a, b).unwrap();
        let request = DmRequest {
            request_id: zaun_community_protocol::ids::DmRequestId::from_bytes([5; 16]),
            from: a,
            to: b,
            note: None,
            kem_pk: Opaque(p.key.public_key().to_vec()),
            sig: Opaque(p.sig.clone()),
            from_key: Opaque(ka.public_key().as_bytes().to_vec()),
            created_at: 0,
            expires_at: 1,
        };
        let mut pins = PinMap::new();
        assert!(!check_request(&pins, c, &request).unwrap(), "first sight");
        pins.insert(a, key_hash(&ka.public_key()));
        assert!(check_request(&pins, c, &request).unwrap());
        // A host that swapped the requester's key after it was pinned is refused.
        let mut swapped = request.clone();
        let other = SecretKey::generate().unwrap();
        swapped.from_key = Opaque(other.public_key().as_bytes().to_vec());
        assert!(check_request(&pins, c, &swapped).is_err());

        let sealed = answer(&kb, c, &request, "https://simplex.chat/i#x").unwrap();
        let kept = Kept {
            to: b,
            seed: b64::encode(p.key.seed()),
            persona: Persona {
                name: "Ada".into(),
                picture: None,
                label: None,
            },
        };
        let kb_pub = kb.public_key();
        let link = open(&PinMap::new(), c, a, &kept, kb_pub.as_bytes(), &sealed).unwrap();
        assert_eq!(link, "https://simplex.chat/i#x");
        let mut pins = PinMap::new();
        pins.insert(b, key_hash(&other.public_key()));
        assert!(open(&pins, c, a, &kept, kb_pub.as_bytes(), &sealed).is_err());
    }
}
