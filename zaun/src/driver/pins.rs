//! `Request::Pin`: a member key's first sight, written to `state.json` before anyone relies on
//! it, so the driver stays the only writer of that file.

use std::sync::PoisonError;

use zaun_community_protocol::ids::{CommunityId, MemberId};

use super::run::Driver;
use crate::error::Result;
use crate::pins::{self, KeyHash, PinMap, Seen};

impl Driver {
    /// Compares `hash` with `member`'s pin, or pins and saves it on first sight.
    pub(crate) fn pin(
        &mut self,
        community: CommunityId,
        member: MemberId,
        hash: KeyHash,
    ) -> Result<Seen> {
        let mut map = self
            .pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&community)
            .cloned()
            .unwrap_or_default();
        let seen = pins::pin(&mut map, member, hash, |map| self.save_pins(community, map))?;
        self.pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(community, map);
        Ok(seen)
    }

    /// Writes `state.json` with `map` as the community's pins: the link's current state, or
    /// the saved one while the link has none. Without either there is no file yet; the first
    /// save of the community takes the pins along.
    fn save_pins(&self, community: CommunityId, map: &PinMap) -> Result<()> {
        let current = self
            .links
            .values()
            .filter(|l| l.community == Some(community))
            .find_map(|l| self.saved(l.friend));
        let saved = current.or_else(|| {
            self.store
                .load_all()
                .into_iter()
                .find(|s| s.community_id == community)
        });
        match saved {
            Some(mut saved) => {
                saved.pins = map.clone();
                self.store.save(&saved)
            }
            None => Ok(()),
        }
    }
}
