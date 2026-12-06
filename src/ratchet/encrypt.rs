//! Encrypting a message: advance the sending chain, encrypt the header, then the padded body (Ratchet.hs `rcEncryptHeader`, `rcEncryptMsg`, `rcCheckCanPad`).
use zeroize::Zeroizing;

use super::envelope::{EncMessageHeader, EncRatchetMessage};
use super::error::{RatchetError, Result};
use super::header::MsgHeader;
use super::kdf::{MessageKey, chain_kdf};
use super::kem_state::RatchetKem;
use super::key::Key32;
use super::lengths::padded_header_len;
use super::pq::PqEncryption;
use super::state::Ratchet;
use super::version::{CURRENT_E2E_VERSION, MIN_SUPPORTED_E2E_VERSION};
use crate::crypto::{aead_encrypt, can_pad};
use crate::encoding::{Decode, DecodeError, Decoder, Encode, EncodeError, Large, Version};

/// What `encrypt_header` hands over for `encrypt_msg`, so the message can be encrypted later (and kept in the store until then).
///
/// It encrypts one body: `encrypt_msg` takes it by value and it has no `Clone`, since a second
/// body under the same AES-GCM key and IV would leak both plaintexts and the GHASH key.
///
/// ```
/// # use simplex_client::ratchet::MsgEncryptKey;
/// fn seal(key: MsgEncryptKey) -> Option<Vec<u8>> {
///     key.encrypt_msg(100, b"once").ok()
/// }
/// ```
///
/// ```compile_fail,E0382
/// # use simplex_client::ratchet::MsgEncryptKey;
/// fn seal_twice(key: MsgEncryptKey) {
///     let _ = key.encrypt_msg(100, b"one");
///     let _ = key.encrypt_msg(100, b"two");
/// }
/// ```
#[derive(PartialEq, Eq, Debug)]
pub struct MsgEncryptKey {
    version: Version,
    key: MessageKey,
    ad: Vec<u8>,
    enc_header: Vec<u8>,
}

impl Ratchet {
    /// `rcEncryptHeader`. `pq` turns the KEM on or off from this message; `None` keeps it. `supported` is the highest ratchet version we speak.
    pub fn encrypt_header(
        &mut self,
        pq: Option<PqEncryption>,
        supported: Version,
    ) -> Result<MsgEncryptKey> {
        let snd = self.snd.as_ref().ok_or(RatchetError::State)?;
        let step = chain_kdf(&snd.cks)?;
        let v = self.versions.current.max(MIN_SUPPORTED_E2E_VERSION);
        let enable = pq.unwrap_or(self.enable_kem);
        // Support, and so the large header, is only ever turned on.
        let support = self.support_kem.enable_with(enable);
        // Peers upgrade their current version when they decrypt this.
        let max_supported = supported.max(if pq == Some(PqEncryption::ON) {
            MIN_SUPPORTED_E2E_VERSION
        } else {
            v
        });
        let header = MsgHeader {
            max_version: max_supported,
            dhrs: self.dhrs_pub.get_or(|| self.dhrs.public())?,
            kem: self.kem.as_ref().map(RatchetKem::header_params),
            pn: self.pn,
            ns: self.ns,
        };
        let (body, tag) = aead_encrypt(
            &snd.hks.aes(),
            &step.header_iv,
            padded_header_len(support),
            &self.ad,
            &header.to_bytes()?,
        )?;
        let enc_header = EncMessageHeader {
            version: v,
            iv: step.header_iv,
            tag,
            body,
            legacy: false,
        }
        .to_bytes()?;
        let ns = self
            .ns
            .checked_add(1)
            .ok_or(RatchetError::BadState("message counter"))?;
        let key = MsgEncryptKey {
            version: v,
            key: step.message,
            ad: self.ad.clone(),
            enc_header,
        };
        if let Some(s) = self.snd.as_mut() {
            s.cks = step.next;
        }
        self.ns = ns;
        self.support_kem = support;
        self.enable_kem = enable;
        self.versions.max_supported = max_supported;
        if let (Some(PqEncryption::OFF), Some(k)) = (pq, self.kem.as_mut()) {
            k.accepted = None;
        }
        Ok(key)
    }

    /// Header and body in one step; `padded_len` is the size of the plaintext after padding.
    pub fn encrypt(
        &mut self,
        msg: &[u8],
        padded_len: usize,
        pq: Option<PqEncryption>,
    ) -> Result<Vec<u8>> {
        self.encrypt_later(msg.len(), padded_len, pq)?
            .encrypt_msg(padded_len, msg)
    }

    /// The header of a message of `msg_len` bytes, whose body `encrypt_msg` encrypts later;
    /// nothing changes when the body would not fit `padded_len`.
    pub fn encrypt_later(
        &mut self,
        msg_len: usize,
        padded_len: usize,
        pq: Option<PqEncryption>,
    ) -> Result<MsgEncryptKey> {
        if !can_pad(msg_len, padded_len) {
            return Err(RatchetError::LargeMsg);
        }
        self.encrypt_header(pq, CURRENT_E2E_VERSION)
    }
}

impl MsgEncryptKey {
    /// `rcEncryptMsg`.
    pub fn encrypt_msg(self, padded_len: usize, msg: &[u8]) -> Result<Vec<u8>> {
        let ad = [self.ad.as_slice(), &self.enc_header].concat();
        let (body, tag) = aead_encrypt(&self.key.key.aes(), &self.key.iv, padded_len, &ad, msg)?;
        let wire = EncRatchetMessage {
            header: self.enc_header,
            tag,
            body,
        };
        Ok(wire.to_bytes()?)
    }

    #[must_use]
    pub fn version(&self) -> Version {
        self.version
    }
}

impl Encode for MsgEncryptKey {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        (
            self.version,
            &self.ad,
            self.key.key.as_bytes(),
            &self.key.iv,
        )
            .encode(out)?;
        Large(self.enc_header.clone()).encode(out)
    }
}

impl Decode for MsgEncryptKey {
    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        let (version, ad, key, iv) = <(Version, Vec<u8>, Vec<u8>, Vec<u8>)>::decode(d)?;
        let (key, bad) = (Zeroizing::new(key), || DecodeError::Invalid("message key"));
        if key.len() != 32 {
            return Err(bad());
        }
        let mut k = Key32::new([0; 32]);
        k.fill(&key);
        Ok(Self {
            version,
            ad,
            key: MessageKey {
                key: k,
                iv: iv.try_into().map_err(|_| bad())?,
            },
            enc_header: Large::decode(d)?.0,
        })
    }
}
