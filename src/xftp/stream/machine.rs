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
use std::collections::BTreeSet;

use crate::crypto::{Alg, CbNonce, KeyPair, PrivateKey, SbKey, sb_xor_at};

use super::super::chunk_open::{fetched_len, open_fetched};
use super::super::commands::Command;
use super::super::description::FileDescription;
use super::super::error::XftpError;
use super::super::mem::{Answer, Call, Tries, check};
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

/// The FGET in hand.
pub(super) struct InHand {
    pub(super) chunk: usize,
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
    pub(super) in_hand: Option<InHand>,
    /// Each chunk's replica being tried. Bounded by the description's chunks.
    pub(super) replica: Vec<usize>,
    pub(super) tries: Tries,
    pub(super) last: Option<XftpError>,
    pub(super) failed: Option<Failure>,
    pub(super) fetched: u64,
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
            in_hand: None,
            replica: vec![0; fd.chunks.len()],
            tries: Tries::default(),
            last: None,
            failed: None,
            fetched: 0,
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

    /// Up to `len` content bytes from `offset`: fewer when a chunk after the first is not held,
    /// none at the end. `None` while the first is not here; it is fetched before anything else.
    ///
    /// # Errors
    /// The stream failed.
    pub fn read(&mut self, offset: u64, len: u64) -> Result<Option<Vec<u8>>, Failure> {
        if let Some(f) = &self.failed {
            return Err(f.clone());
        }
        let Some(front) = &self.front else {
            self.wants.insert(0);
            return Ok(None);
        };
        let content = front.content.clone();
        let size = content.end - content.start;
        if offset >= size || len == 0 {
            return Ok(Some(Vec::new()));
        }
        let (pos, end) = (
            content.start + offset,
            content.start + offset + len.min(size - offset),
        );
        let Some(first) = self.layout.chunk_at(pos) else {
            return Ok(Some(Vec::new()));
        };
        self.playhead = first;
        let mut out = Vec::new();
        let mut at = pos;
        while at < end
            && let Some(i) = self.layout.chunk_at(at)
            && let Some(bytes) = self.cache.get(i)
        {
            let span = self.layout.span(i);
            let (from, to) = (at - span.start, end.min(span.end) - span.start);
            out.extend_from_slice(&bytes[from as usize..to as usize]);
            at = span.start + to;
        }
        if out.is_empty() {
            self.wants.insert(first);
            return Ok(None);
        }
        self.wants.remove(&first);
        sb_xor_at(&self.key, &self.nonce, pos, &mut out).map_err(|e| Failure {
            integrity: false,
            detail: e.to_string(),
        })?;
        Ok(Some(out))
    }

    /// A read from `offset` is no longer waited for: its chunk is not fetched for it.
    pub fn release(&mut self, offset: u64) {
        let start = self.front.as_ref().map_or(0, |f| f.content.start);
        if let Some(i) = self.layout.chunk_at(start + offset) {
            self.wants.remove(&i);
        }
    }

    /// Stops the stream: every read after fails with `why`, and the chunks held are dropped.
    pub fn fail(&mut self, why: &XftpError) {
        if self.failed.is_none() {
            self.failed = Some(why.into());
        }
        self.cache.clear();
        self.wants.clear();
    }

    /// The next FGET, or `None` while nothing needs fetching.
    ///
    /// # Errors
    /// Every replica of a needed chunk failed, or a replica's key is malformed.
    pub fn next_call(&mut self) -> Result<Option<Box<Call>>, XftpError> {
        if self.failed.is_some() {
            return Ok(None);
        }
        let Some((chunk, pass)) = self.pick() else {
            return Ok(None);
        };
        let c = &self.fd.chunks[chunk];
        let Some(r) = c.replicas.get(self.replica[chunk]) else {
            let why = XftpError::Description(format!("chunk {} has no replicas", c.chunk_no));
            let e = self.last.take().unwrap_or(why);
            self.fail(&e);
            return Err(e);
        };
        let key = PrivateKey::from_der(&r.replica_key)
            .map_err(|_| XftpError::Description("bad replica key".into()))?;
        let dh = KeyPair::generate(Alg::X25519)?;
        let call = Call {
            server: r.server.clone(),
            key: Some(key),
            entity: r.replica_id.clone(),
            cmd: Command::Get {
                rcv_dh_key: dh.public.clone(),
            },
            file: Vec::new(),
            max_file: fetched_len(c.chunk_size)?,
        };
        self.in_hand = Some(InHand { chunk, dh, pass });
        Ok(Some(Box::new(call)))
    }

    /// A chunk that fails its checks, or a replica that keeps failing, is tried elsewhere.
    ///
    /// # Errors
    /// No command was in hand, the transfer was cancelled, or chunk 0 or the whole file failed
    /// its checks.
    pub fn on_answer(&mut self, answer: Answer) -> Result<(), XftpError> {
        let Some(h) = self.in_hand.take() else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        let c = &self.fd.chunks[h.chunk];
        let opened = answer.and_then(|(response, body)| {
            open_fetched(&h.dh.private, response, body, c.chunk_size, &c.digest)
        });
        match opened {
            Ok(bytes) => {
                self.tries.reset();
                self.fetched += bytes.len() as u64;
                self.arrived(h.chunk, bytes, h.pass)?;
            }
            Err(XftpError::Cancelled) => return Err(XftpError::Cancelled),
            Err(e) if self.tries.again(&e) => {}
            Err(e) => {
                self.replica[h.chunk] += 1;
                self.tries.reset();
                self.last = Some(e);
            }
        }
        Ok(())
    }
}
