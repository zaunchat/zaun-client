//! Reads of a stream's content: the bytes of held chunks, decrypted at their offset, and the reads given up.
use crate::crypto::sb_xor_at;

use super::machine::{Failure, MemStream};

impl MemStream {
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
}
