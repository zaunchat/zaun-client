//! Reading a file in memory from its description in any order: the chunks a read needs, then a few ahead, then the rest in order for the whole-file checks.
//!
//! **Integrity.** Every chunk's SHA-256 is in the description, which came over the same
//! end-to-end channel (and from the same party) as the key and nonce; no byte of a chunk is used
//! before its digest matched (`open_fetched`). XSalsa20 is a keystream XOR, so a checked
//! ciphertext chunk decrypts to exactly the plaintext the description's author encrypted, at any
//! offset (`sb_xor_at`). What a read cannot know before every chunk was read in order: the
//! SHA-512 of the whole encrypted file, its Poly1305 tag, and the content's SHA3-256 (what an
//! application was promised). They add nothing against a file server or the network, which
//! cannot forge a chunk without a SHA-256 second preimage, but they catch an author whose
//! description and file disagree. `verdict` gives them once the last chunk went through.
use std::collections::{BTreeMap, BTreeSet};

use crate::crypto::{CbNonce, KeyPair, SbKey};

use super::super::description::FileDescription;
use super::super::error::XftpError;
use super::super::mem::{Tries, check};
use super::cache::ChunkCache;
use super::layout::{Front, Layout};
use super::verdict::{Checked, Verdict};

/// Why a stream cannot go on, for every read after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// A check failed (a length, the header, the whole-file digest or tag), rather than the network.
    pub integrity: bool,
    pub detail: String,
}

impl From<&XftpError> for Failure {
    fn from(e: &XftpError) -> Self {
        Self {
            integrity: matches!(e, XftpError::Mismatch(_)),
            detail: e.to_string(),
        }
    }
}

/// An FGET out.
pub(super) struct InHand {
    pub(super) dh: KeyPair,
    /// Fetched only for the checks: fed to them, not kept.
    pub(super) pass: bool,
}

pub struct MemStream {
    pub(super) fd: FileDescription,
    pub(super) key: SbKey,
    pub(super) nonce: CbNonce,
    pub(super) layout: Layout,
    pub(super) cache: ChunkCache,
    pub(super) front: Option<Front>,
    pub(super) verdict: Option<Verdict>,
    /// The next chunk the checks need.
    pub(super) cursor: usize,
    pub(super) outcome: Option<Result<Checked, Failure>>,
    /// Chunks reads wait for. Eviction: a chunk leaves once read or given up (`release`).
    pub(super) wants: BTreeSet<usize>,
    /// The chunk the last read started in; reading ahead starts there.
    pub(super) playhead: usize,
    /// How many bytes past the playhead are fetched before anyone asks.
    pub(super) ahead: u64,
    /// The FGETs out, by chunk. Eviction: a chunk leaves when answered; bounded by the
    /// description's chunks.
    pub(super) in_hand: BTreeMap<usize, InHand>,
    /// Each chunk's replica being tried, and its tries there. Bounded by the description's chunks.
    pub(super) replica: Vec<usize>,
    pub(super) tries: Vec<Tries>,
    pub(super) last: Option<XftpError>,
    pub(super) failed: Option<Failure>,
    pub(super) fetched: u64,
    /// What the application was promised: the content's length and SHA3-256 (`expect`).
    pub(super) promised: Option<(u64, [u8; 32])>,
}

impl MemStream {
    /// Refuses what [`MemDownload::new`](super::super::MemDownload::new) refuses. At most
    /// `cache_bytes` of chunks are held (one chunk at least) and up to `ahead` bytes past the
    /// last read are fetched early, within half the cache.
    pub fn new(
        fd: &FileDescription,
        limit: u64,
        cache_bytes: u64,
        ahead: u64,
    ) -> Result<Self, XftpError> {
        check(fd, limit)?;
        Ok(Self {
            key: SbKey::from_slice(&fd.key)?,
            nonce: CbNonce::from_slice(&fd.nonce)?,
            layout: Layout::new(fd),
            cache: ChunkCache::new(cache_bytes),
            front: None,
            verdict: None,
            cursor: 0,
            outcome: None,
            wants: BTreeSet::new(),
            playhead: 0,
            ahead: ahead.min(cache_bytes / 2),
            in_hand: BTreeMap::new(),
            replica: vec![0; fd.chunks.len()],
            tries: (0..fd.chunks.len()).map(|_| Tries::default()).collect(),
            last: None,
            failed: None,
            fetched: 0,
            promised: None,
            fd: fd.clone(),
        })
    }

    /// The content's length, once chunk 0 told it.
    #[must_use]
    pub fn size(&self) -> Option<u64> {
        self.front.as_ref().map(|f| f.content.end - f.content.start)
    }

    /// The name the sender gave, once chunk 0 told it.
    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.front.as_ref().map(|f| f.header.file_name.as_str())
    }

    /// Encrypted bytes fetched (again after an eviction too) and the file's total.
    #[must_use]
    pub const fn progress(&self) -> (u64, u64) {
        (self.fetched, self.fd.size)
    }

    /// The whole-file checks, once every chunk went through them; then nothing more needs fetching
    /// unless a read asks for a chunk no longer held.
    #[must_use]
    pub const fn verdict(&self) -> Option<&Result<Checked, Failure>> {
        self.outcome.as_ref()
    }

    /// Why the stream stopped, if it did.
    #[must_use]
    pub const fn failure(&self) -> Option<&Failure> {
        self.failed.as_ref()
    }

    /// Stops the stream: every read after fails with `why`, and the chunks held are dropped.
    pub fn fail(&mut self, why: &XftpError) {
        if self.failed.is_none() {
            self.failed = Some(why.into());
        }
        self.cache.clear();
        self.wants.clear();
    }
}
