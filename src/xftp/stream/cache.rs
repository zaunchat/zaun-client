//! Checked encrypted chunks held for reads under a byte cap, the least recently used leaving first.
use std::collections::BTreeMap;

pub(super) struct ChunkCache {
    cap: u64,
    used: u64,
    clock: u64,
    /// Eviction: when an insert would pass `cap`, least recently used first; the chunk just
    /// inserted stays even when it alone is over the cap.
    chunks: BTreeMap<usize, (u64, Vec<u8>)>,
}

impl ChunkCache {
    pub(super) const fn new(cap: u64) -> Self {
        Self {
            cap,
            used: 0,
            clock: 0,
            chunks: BTreeMap::new(),
        }
    }

    pub(super) fn contains(&self, i: usize) -> bool {
        self.chunks.contains_key(&i)
    }

    /// Chunk `i`, which now counts as just used.
    pub(super) fn get(&mut self, i: usize) -> Option<&[u8]> {
        self.clock += 1;
        let now = self.clock;
        self.chunks.get_mut(&i).map(|(used, bytes)| {
            *used = now;
            bytes.as_slice()
        })
    }

    /// Chunk `i` without marking it used (the whole-file checks read it once, in order).
    pub(super) fn peek(&self, i: usize) -> Option<&[u8]> {
        self.chunks.get(&i).map(|(_, b)| b.as_slice())
    }

    pub(super) fn insert(&mut self, i: usize, bytes: Vec<u8>) {
        let len = bytes.len() as u64;
        while self.used + len > self.cap {
            let oldest = (self.chunks.iter())
                .filter(|(k, _)| **k != i)
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| *k);
            let Some(k) = oldest else { break };
            self.remove(k);
        }
        self.clock += 1;
        if let Some((_, old)) = self.chunks.insert(i, (self.clock, bytes)) {
            self.used -= old.len() as u64;
        }
        self.used += len;
    }

    fn remove(&mut self, i: usize) {
        if let Some((_, b)) = self.chunks.remove(&i) {
            self.used -= b.len() as u64;
        }
    }

    pub(super) fn clear(&mut self) {
        self.chunks.clear();
        self.used = 0;
    }
}
