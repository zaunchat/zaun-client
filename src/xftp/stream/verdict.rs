//! The whole-file checks, run over the chunks strictly in order whatever order reads come in: the SHA-512 of the encrypted file, its tag, and the SHA3-256 of the content (Crypto.hs `decryptChunks`; Agent.hs `decryptFile`).
use std::ops::Range;

use sha2::{Digest, Sha512};
use sha3::Sha3_256;
use subtle::ConstantTimeEq;

use crate::crypto::{CbNonce, SbKey, SbState};

use super::super::error::XftpError;
use super::super::version::AUTH_TAG_SIZE;

/// A file every check passed: its content's length and SHA3-256, what an application compares
/// with what it was promised (a Zaun attachment's `size` and `sha3_256`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub size: u64,
    pub sha3_256: [u8; 32],
}

pub(super) struct Verdict {
    state: SbState,
    file: Sha512,
    content: Sha3_256,
    /// Encrypted bytes fed so far.
    fed: u64,
    /// The stream before the tag.
    plain_len: u64,
    range: Range<u64>,
    /// Eviction: never grows past `AUTH_TAG_SIZE`, as only bytes past `plain_len` land here.
    tag: Vec<u8>,
}

impl Verdict {
    pub(super) fn new(key: &SbKey, nonce: &CbNonce, total: u64, range: Range<u64>) -> Self {
        Self {
            state: SbState::new(key, nonce),
            file: Sha512::new(),
            content: Sha3_256::new(),
            fed: 0,
            plain_len: total.saturating_sub(AUTH_TAG_SIZE as u64),
            range,
            tag: Vec::with_capacity(AUTH_TAG_SIZE),
        }
    }

    /// The next chunk, in order.
    pub(super) fn feed(&mut self, chunk: &[u8]) {
        self.file.update(chunk);
        let left = self.plain_len.saturating_sub(self.fed);
        let cipher = usize::try_from(left).map_or(chunk.len(), |l| l.min(chunk.len()));
        let mut plain = chunk[..cipher].to_vec();
        self.state.decrypt(&mut plain);
        let at = self.fed;
        let clip =
            |pos: u64| usize::try_from(pos.saturating_sub(at)).map_or(cipher, |p| p.min(cipher));
        let (from, to) = (clip(self.range.start), clip(self.range.end));
        if from < to {
            self.content.update(&plain[from..to]);
        }
        self.tag.extend_from_slice(&chunk[cipher..]);
        self.fed += chunk.len() as u64;
    }

    /// Once every chunk was fed: the file's digest (`expected`) and tag, then the content's hash.
    pub(super) fn finish(self, expected: &[u8]) -> Result<Checked, XftpError> {
        if self.fed != self.plain_len + AUTH_TAG_SIZE as u64 {
            return Err(XftpError::Mismatch("file size"));
        }
        if !bool::from(self.file.finalize().as_slice().ct_eq(expected)) {
            return Err(XftpError::Mismatch("file digest"));
        }
        let tag = self.state.tag();
        if self.tag.len() != AUTH_TAG_SIZE || !bool::from(self.tag.as_slice().ct_eq(&tag)) {
            return Err(XftpError::Mismatch("file authentication tag"));
        }
        Ok(Checked {
            size: self.range.end - self.range.start,
            sha3_256: self.content.finalize().into(),
        })
    }
}
