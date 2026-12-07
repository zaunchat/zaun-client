//! [`Pieces`]: images out of `expression.fetch` answers, whole or in pieces, each checked
//! against its hash before it is used.

use std::collections::HashMap;

use zaun_community_protocol::command::expression::Fetched;
use zaun_community_protocol::crypto::content_hash;

/// Images being assembled. Bounded by what the client asked for: an entry leaves when its
/// image is whole (or fails its hash), and an answer for an image not asked for starts none.
#[derive(Debug, Default)]
pub struct Pieces {
    partial: HashMap<[u8; 32], Vec<u8>>,
}

/// What one answer gave.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Taken {
    /// Images now whole, their hash checked.
    pub whole: Vec<([u8; 32], Vec<u8>)>,
    /// Images that need another request: the hash and the offset to ask from.
    pub more: Vec<([u8; 32], u64)>,
    /// Hashes the host has no image for, or whose bytes did not match.
    pub missing: Vec<[u8; 32]>,
}

fn hash_of(bytes: &[u8]) -> Option<[u8; 32]> {
    bytes.try_into().ok()
}

impl Pieces {
    /// Takes one answer.
    pub fn take(&mut self, answer: &Fetched) -> Taken {
        let mut out = Taken::default();
        out.missing
            .extend(answer.missing.iter().filter_map(|h| hash_of(h)));
        for part in &answer.parts {
            let Some(hash) = hash_of(&part.sha3_256) else {
                continue;
            };
            let have = self.partial.entry(hash).or_default();
            if part.offset != have.len() as u64 {
                // Out of order: start again from what is held.
                out.more.push((hash, have.len() as u64));
                continue;
            }
            have.extend_from_slice(&part.data);
            if (have.len() as u64) < part.size {
                out.more.push((hash, have.len() as u64));
                continue;
            }
            let bytes = self.partial.remove(&hash).unwrap_or_default();
            if content_hash(&bytes) == hash && bytes.len() as u64 == part.size {
                out.whole.push((hash, bytes));
            } else {
                out.missing.push(hash);
            }
        }
        out
    }
}
