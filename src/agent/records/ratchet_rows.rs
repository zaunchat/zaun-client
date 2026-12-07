//! A connection's ratchet in two rows: the part every message changes, and the associated data and KEM state (most of the bytes), written only when a ratchet step changed them.
use zeroize::Zeroizing;

use super::keys::{Batch, NS, key, ratchet_key};
use crate::agent::client::ConnId;
use crate::agent::error::Result;
use crate::ratchet::Ratchet;
use crate::store::Store;

/// The ratchet's associated data and KEM state.
pub fn ratchet_kem_key(c: ConnId) -> Vec<u8> {
    key(b'k', c, None)
}

impl Batch {
    /// `rc`'s rows; the KEM row only when it differs from `stored`'s, the ratchet last stored
    /// for `c` in two rows. Both go in this batch, so in one transaction.
    pub fn ratchet(
        &mut self,
        c: ConnId,
        rc: &Ratchet,
        stored: Option<&Ratchet>,
    ) -> Result<&mut Self> {
        if stored.is_none_or(|s| !s.same_cold(rc)) {
            self.put_bytes(ratchet_kem_key(c), &rc.to_stored_cold()?);
        }
        Ok(self.put_bytes(ratchet_key(c), &rc.to_stored_hot()?))
    }
}

/// `c`'s ratchet. One stored in a single row (format 1, before 0.7.0) is stored in two rows
/// here, so that later saves can leave the KEM row alone.
pub fn load_ratchet(store: &mut Store, c: ConnId) -> Result<Option<Ratchet>> {
    let Some(hot) = store.get(NS, &ratchet_key(c))?.map(Zeroizing::new) else {
        return Ok(None);
    };
    let cold = store.get(NS, &ratchet_kem_key(c))?.map(Zeroizing::new);
    let rc = Ratchet::from_stored(&hot, cold.as_ref().map(|v| v.as_slice()))?;
    if Ratchet::is_one_row(&hot) {
        let mut b = Batch::default();
        b.ratchet(c, &rc, None)?;
        b.apply(store)?;
    }
    Ok(Some(rc))
}
