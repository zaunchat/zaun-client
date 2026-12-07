//! The stored form in two rows (format 2): what every message changes, and the associated data and KEM keys, which only a ratchet step changes and which are most of the bytes. A format 1 row, the whole ratchet in one, still loads.
use zeroize::Zeroizing;

use super::codec::STORED_SKIPPED;
use super::state::Ratchet;
use super::version::RatchetVersions;
use crate::crypto::Memo;
use crate::encoding::{Decode, DecodeError, Decoder, Encode, EncodeError};

const HOT: u8 = 2;
const COLD: u8 = 1;
/// What the hot row takes besides its skipped keys, at most: keys, counters, flags.
const HOT_BASE: usize = 512;
/// What the cold row takes, at most: two sntrup761 key pairs' worth and the associated data.
const COLD_BASE: usize = 8192;

impl Ratchet {
    /// The row every message rewrites: everything but the associated data and the KEM state.
    pub fn to_stored_hot(&self) -> Result<Zeroizing<Vec<u8>>, EncodeError> {
        let capacity = HOT_BASE + STORED_SKIPPED * self.skipped.len();
        let mut out = Zeroizing::new(Vec::with_capacity(capacity));
        HOT.encode(&mut out)?;
        let v = &self.versions;
        (v.current, v.max_supported, &self.vc_pq, &self.dhrs).encode(&mut out)?;
        (
            self.support_kem,
            self.enable_kem,
            self.snd_kem,
            self.rcv_kem,
        )
            .encode(&mut out)?;
        (&self.rk, &self.snd, &self.rcv).encode(&mut out)?;
        (self.ns, self.nr, self.pn, &self.nhks, &self.nhkr).encode(&mut out)?;
        self.skipped.encode(&mut out)?;
        Ok(out)
    }

    /// The row only a ratchet step (or a new ratchet) changes.
    pub fn to_stored_cold(&self) -> Result<Zeroizing<Vec<u8>>, EncodeError> {
        let mut out = Zeroizing::new(Vec::with_capacity(COLD_BASE));
        (COLD, &self.ad, &self.kem).encode(&mut out)?;
        Ok(out)
    }

    /// Whether `other` has the same cold row, so storing `self` after it needs only the hot one.
    #[must_use]
    pub fn same_cold(&self, other: &Self) -> bool {
        self.ad == other.ad && self.kem == other.kem
    }

    /// Whether `row` is a format 1 row, the whole ratchet, which is stored in two from now on.
    #[must_use]
    pub fn is_one_row(row: &[u8]) -> bool {
        row.first() != Some(&HOT)
    }

    /// The ratchet from its hot row and cold row, or from a format 1 row alone.
    pub fn from_stored(hot: &[u8], cold: Option<&[u8]>) -> Result<Self, DecodeError> {
        if Self::is_one_row(hot) {
            return Self::from_bytes(hot);
        }
        let cold = cold.ok_or(DecodeError::Invalid("ratchet without its KEM row"))?;
        let mut c = Decoder::new(cold);
        if u8::decode(&mut c)? != COLD {
            return Err(DecodeError::Invalid("ratchet KEM row format"));
        }
        let (ad, kem) = <_>::decode(&mut c)?;
        c.finish()?;
        let mut d = Decoder::new(hot);
        u8::decode(&mut d)?;
        let (current, max_supported, vc_pq, dhrs) = <_>::decode(&mut d)?;
        let (support_kem, enable_kem, snd_kem, rcv_kem) = <_>::decode(&mut d)?;
        let (rk, snd, rcv) = <_>::decode(&mut d)?;
        let (ns, nr, pn, nhks, nhkr) = <_>::decode(&mut d)?;
        let skipped = <_>::decode(&mut d)?;
        d.finish()?;
        Ok(Self {
            versions: RatchetVersions {
                current,
                max_supported,
            },
            ad,
            vc_pq,
            dhrs,
            dhrs_pub: Memo::default(),
            kem,
            support_kem,
            enable_kem,
            snd_kem,
            rcv_kem,
            rk,
            snd,
            rcv,
            ns,
            nr,
            pn,
            nhks,
            nhkr,
            skipped,
        })
    }
}
