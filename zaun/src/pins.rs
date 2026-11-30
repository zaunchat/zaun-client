//! Trust on first sight for member keys: the SHA3-256 of each member's key as first seen, so a
//! host cannot swap a member's key later, and a fingerprint of it to compare out of band.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::ids::{CommunityId, MemberId};
use zaun_community_protocol::keys::PublicKey;

/// A key's SHA3-256 (over its whole encoding, suite byte included).
pub(crate) type KeyHash = [u8; 32];

/// One community's pins. Eviction: none while the community is kept; the map goes with the
/// community's store directory. Nothing the host says removes a pin, or it could reset one.
pub(crate) type PinMap = BTreeMap<MemberId, KeyHash>;

/// Every community's pins, shared by the [`Client`](crate::Client) handle (read), the voice
/// sessions (read) and the driver (the only writer, which saves them in `state.json`).
pub(crate) type Book = Arc<Mutex<BTreeMap<CommunityId, PinMap>>>;

/// Bytes of the key hash a fingerprint shows: 192 bits, the strength of ML-DSA-65 (NIST
/// category 3), so matching it with another key is out of reach even with Grover's search.
const FINGERPRINT_BYTES: usize = 24;

/// The hash a key is pinned under.
pub(crate) fn key_hash(key: &PublicKey) -> KeyHash {
    content_hash(key.as_bytes())
}

/// How a key compares with a member's pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// No pin yet: this is the first sight.
    New,
    /// The pinned key.
    Same,
    /// Another key than the pinned one.
    Changed,
}

/// Compares `hash` with `member`'s pin.
pub(crate) fn seen(pins: &PinMap, member: &MemberId, hash: &KeyHash) -> Seen {
    match pins.get(member) {
        None => Seen::New,
        Some(pinned) if pinned == hash => Seen::Same,
        Some(_) => Seen::Changed,
    }
}

/// Pins `hash` for `member` unless a pin exists, then `save`s the pins; a failed save takes
/// the new pin back, so nothing relies on a pin that is not on disk.
///
/// # Errors
/// What `save` returned.
pub(crate) fn pin<E>(
    pins: &mut PinMap,
    member: MemberId,
    hash: KeyHash,
    save: impl FnOnce(&PinMap) -> Result<(), E>,
) -> Result<Seen, E> {
    let verdict = seen(pins, &member, &hash);
    match verdict {
        Seen::Same | Seen::Changed => return Ok(verdict),
        Seen::New => {}
    }
    pins.insert(member, hash);
    if let Err(e) = save(pins) {
        pins.remove(&member);
        return Err(e);
    }
    Ok(Seen::New)
}

/// A key hash for people to compare: 12 groups of 4 hex digits.
pub(crate) fn fingerprint(hash: &KeyHash) -> String {
    let mut out = String::with_capacity(FINGERPRINT_BYTES * 5 / 2);
    for (i, pair) in hash[..FINGERPRINT_BYTES].chunks(2).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        for b in pair {
            let _ = write!(out, "{b:02x}");
        }
    }
    out
}

/// `Send` natively, where a stay runs on its own thread; nothing in WebAssembly, where it runs
/// on the page's one thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> MaybeSend for T {}
/// See the native definition.
#[cfg(target_arch = "wasm32")]
pub(crate) trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T> MaybeSend for T {}

/// How a stay looks up and records pins.
pub(crate) trait Pins: MaybeSend {
    /// The member's pin, if any.
    fn pinned(&self, member: &MemberId) -> Option<KeyHash>;
    /// Pins `hash` on first sight and returns once it is saved, or compares it with the pin.
    ///
    /// # Errors
    /// The pin could not be saved; it is not kept then.
    fn pin(&mut self, member: MemberId, hash: KeyHash) -> Result<Seen, String>;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use zaun_community_protocol::crypto::SecretKey;

    /// Pins in memory, counting saves; clones share them, as a stay and its client do.
    #[derive(Clone, Default)]
    pub(crate) struct Memory(Arc<Mutex<State>>);

    #[derive(Default)]
    pub(crate) struct State {
        pub(crate) map: PinMap,
        pub(crate) saves: usize,
        pub(crate) fail: bool,
    }

    impl Memory {
        pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }
    }

    impl Pins for Memory {
        fn pinned(&self, member: &MemberId) -> Option<KeyHash> {
            self.state().map.get(member).copied()
        }

        fn pin(&mut self, member: MemberId, hash: KeyHash) -> Result<Seen, String> {
            let mut state = self.state();
            let State { map, saves, fail } = &mut *state;
            pin(map, member, hash, |_| {
                *saves += 1;
                if *fail {
                    Err("disk full".into())
                } else {
                    Ok(())
                }
            })
        }
    }

    const M: MemberId = MemberId::from_bytes([4; 16]);

    #[test]
    fn the_first_key_is_pinned_and_saved_and_only_that_key_matches_later() {
        let (a, b) = (
            key_hash(&SecretKey::generate().unwrap().public_key()),
            key_hash(&SecretKey::generate().unwrap().public_key()),
        );
        let mut pins = Memory::default();
        assert_eq!(pins.pin(M, a), Ok(Seen::New));
        assert_eq!((pins.pinned(&M), pins.state().saves), (Some(a), 1));
        assert_eq!(pins.pin(M, a), Ok(Seen::Same));
        assert_eq!(pins.pin(M, b), Ok(Seen::Changed));
        // Neither a repeat nor a change is saved, and the change does not replace the pin.
        assert_eq!((pins.pinned(&M), pins.state().saves), (Some(a), 1));
    }

    #[test]
    fn a_pin_that_could_not_be_saved_is_not_kept() {
        let a = key_hash(&SecretKey::generate().unwrap().public_key());
        let mut pins = Memory::default();
        pins.state().fail = true;
        assert!(pins.pin(M, a).is_err());
        assert_eq!(pins.pinned(&M), None);
    }

    #[test]
    fn a_fingerprint_is_twelve_groups_of_four_hex_digits_of_the_hash() {
        let mut hash = [0u8; 32];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = u8::try_from(i).unwrap();
        }
        assert_eq!(
            fingerprint(&hash),
            "0001 0203 0405 0607 0809 0a0b 0c0d 0e0f 1011 1213 1415 1617"
        );
        let key = SecretKey::generate().unwrap().public_key();
        assert_eq!(key_hash(&key), content_hash(key.as_bytes()));
    }
}
