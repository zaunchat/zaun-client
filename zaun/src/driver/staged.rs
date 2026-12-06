//! A root rotation made again to a next key staged before (specification §4.6): the same
//! commitment as the rotation whose answer was lost, so the staged key stays the one the
//! host's descriptor may already commit to.

use zaun_community_protocol::client::owner::Rotated;
use zaun_community_protocol::crypto::{self, SecretKey};
use zaun_community_protocol::signed::{
    CommunityDescriptor, RootRotation, SignedObject, SignedRootRotation,
};

use crate::error::{Error, Result};

/// `owner::rotate_root` with `next` as the fresh recovery key instead of a new one.
pub(super) fn restaged(
    current: &CommunityDescriptor,
    recovery: &SecretKey,
    next: SecretKey,
    now_ms: u64,
) -> Result<Rotated> {
    let bad = |e: String| Error::Protocol(e);
    let new_root = recovery.public_key();
    let last_seq = match current.rotations.last() {
        Some(r) => {
            RootRotation::decode_unverified(&r.bytes)
                .map_err(|e| bad(e.to_string()))?
                .rotation_seq
        }
        None => 0,
    };
    let next_root_hash = crypto::next_root_hash(&next.public_key());
    let rotation = RootRotation {
        community_id: current.community_id,
        rotation_seq: last_seq.saturating_add(1),
        old_root: current.root_public_key.clone(),
        new_root: new_root.clone(),
        next_root_hash,
        issued_at: now_ms,
    };
    let link = SignedRootRotation::sign(&rotation, recovery).map_err(|e| bad(e.to_string()))?;
    Ok(Rotated {
        link,
        new_root,
        next_root_hash,
        recovery: next,
    })
}
