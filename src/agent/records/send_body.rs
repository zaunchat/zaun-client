//! What a queued message keeps to SEND: the sealed body, or, for a ratchet message, its message key and plaintext, encrypted at each attempt as 7.1.4 does (AgentStore.hs `SndMsgPrepData`, Agent.hs `runSmpQueueMsgDelivery`, AGPL-3.0-only).
use zeroize::Zeroizing;

use crate::encoding::{Decode, DecodeError, Decoder, Encode, EncodeError, Large, Version};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SendBody {
    /// The `ClientMsgEnvelope` to SEND as it is: a confirmation, or one sealed for a queue other
    /// than the one the connection sends to.
    Sealed(Vec<u8>),
    /// A ratchet message, which a few kilobytes hold instead of the 16 KB padded body.
    Deferred(Deferred),
}

/// The ratchet step a message took when it was queued; the body is encrypted with it, and
/// sealed for the connection's send queue, at each attempt. A retry so carries the same
/// ratchet message, which the peer takes once.
#[derive(Clone, PartialEq, Eq)]
pub struct Deferred {
    pub agent_version: Version,
    /// The encoded `MsgEncryptKey`: the encrypted header and the message key.
    pub key: Zeroizing<Vec<u8>>,
    /// The length the ratchet pads `plain` to.
    pub padded_len: u32,
    /// The `AgentMessage`, before the ratchet encrypts it.
    pub plain: Zeroizing<Vec<u8>>,
}

impl From<Vec<u8>> for SendBody {
    fn from(body: Vec<u8>) -> Self {
        Self::Sealed(body)
    }
}

impl std::fmt::Debug for Deferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Deferred({} bytes)", self.plain.len())
    }
}

/// `Large` without the copy into a `Vec` that would outlive the encoding unwiped.
fn large(b: &[u8], out: &mut Vec<u8>) -> Result<(), EncodeError> {
    let len = u16::try_from(b.len()).map_err(|_| EncodeError::TooLong {
        what: "Large",
        len: b.len(),
        max: usize::from(u16::MAX),
    })?;
    len.encode(out)?;
    out.extend_from_slice(b);
    Ok(())
}

impl Encode for Deferred {
    fn encode(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        self.agent_version.encode(out)?;
        large(&self.key, out)?;
        self.padded_len.encode(out)?;
        large(&self.plain, out)
    }
}

impl Decode for Deferred {
    fn decode(d: &mut Decoder<'_>) -> Result<Self, DecodeError> {
        let (agent_version, Large(key), padded_len, Large(plain)) = <_>::decode(d)?;
        Ok(Self {
            agent_version,
            key: Zeroizing::new(key),
            padded_len,
            plain: Zeroizing::new(plain),
        })
    }
}
