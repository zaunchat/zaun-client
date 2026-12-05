//! Where a file's bytes sit: chunks of the encrypted stream, then inside it the length, the header, the content, the padding and the tag (Crypto.hs `encryptFile`, `decryptChunks`).
use std::ops::Range;

use crate::crypto::{CbNonce, SbKey, sb_xor_at};

use super::super::description::FileDescription;
use super::super::error::XftpError;
use super::super::file_header::FileHeader;
use super::super::version::AUTH_TAG_SIZE;

/// The declared length and the header fit in this much of the stream's front (`Plain`'s prefix).
const PREFIX: usize = 8 + 1024;

/// The chunks' places in the encrypted stream.
#[derive(Debug, Clone)]
pub(super) struct Layout {
    /// Where each chunk starts, then the end. Bounded by the description's chunks.
    starts: Vec<u64>,
}

impl Layout {
    pub(super) fn new(fd: &FileDescription) -> Self {
        let mut starts = Vec::with_capacity(fd.chunks.len() + 1);
        let mut at = 0u64;
        starts.push(at);
        for c in &fd.chunks {
            at += u64::from(c.chunk_size);
            starts.push(at);
        }
        Self { starts }
    }

    pub(super) fn chunks(&self) -> usize {
        self.starts.len() - 1
    }

    /// The encrypted bytes chunk `i` holds.
    pub(super) fn span(&self, i: usize) -> Range<u64> {
        self.starts[i]..self.starts[i + 1]
    }

    /// The chunk holding encrypted byte `pos`.
    pub(super) fn chunk_at(&self, pos: u64) -> Option<usize> {
        if pos >= self.total() {
            return None;
        }
        Some(self.starts.partition_point(|&s| s <= pos) - 1)
    }

    /// The encrypted stream's length, the tag included.
    pub(super) fn total(&self) -> u64 {
        self.starts.last().copied().unwrap_or(0)
    }
}

/// What the front of the stream says: the sender's file name and where the content lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Front {
    pub(super) header: FileHeader,
    /// The content's stream positions: after the length and the header, before the padding.
    pub(super) content: Range<u64>,
}

/// Reads the length and the header off chunk 0, which its digest checked.
pub(super) fn read_front(
    chunk0: &[u8],
    total: u64,
    key: &SbKey,
    nonce: &CbNonce,
) -> Result<Front, XftpError> {
    let mut front = chunk0[..chunk0.len().min(PREFIX)].to_vec();
    sb_xor_at(key, nonce, 0, &mut front)?;
    let (len, rest) = front
        .split_first_chunk::<8>()
        .ok_or(XftpError::Mismatch("file length"))?;
    let declared =
        u64::try_from(i64::from_be_bytes(*len)).map_err(|_| XftpError::Mismatch("file length"))?;
    let (header, used) = FileHeader::parse(rest).map_err(|_| XftpError::Mismatch("file header"))?;
    let start = 8 + used as u64;
    let end = declared
        .checked_add(8)
        .filter(|&e| e >= start)
        .ok_or(XftpError::Mismatch("file length"))?;
    // The padding may be empty; the tag is never content.
    if end > total.saturating_sub(AUTH_TAG_SIZE as u64) {
        return Err(XftpError::Mismatch("file length"));
    }
    Ok(Front {
        header,
        content: start..end,
    })
}
