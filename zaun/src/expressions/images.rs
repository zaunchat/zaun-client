//! [`ImageCache`]: expression images by SHA3-256. An image never changes under its hash, so
//! an entry is never stale; it is evicted only for room.

use std::collections::HashMap;

use zaun_community_protocol::crypto::content_hash;

/// The default bound of an [`ImageCache`]: room for the largest catalogue's emoji several
/// times over, or about sixty large stickers.
pub const IMAGE_CACHE_BYTES: usize = 32 * 1024 * 1024;

/// Images by SHA3-256, at most `cap` bytes in all. Eviction: least recently used first,
/// until the new image fits; an image larger than the whole bound is not kept.
#[derive(Debug, Clone)]
pub struct ImageCache {
    images: HashMap<[u8; 32], (Vec<u8>, u64)>,
    bytes: usize,
    cap: usize,
    clock: u64,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(IMAGE_CACHE_BYTES)
    }
}

impl ImageCache {
    /// An empty cache of at most `cap` bytes.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            images: HashMap::new(),
            bytes: 0,
            cap,
            clock: 0,
        }
    }

    /// The image, marked as just used.
    pub fn get(&mut self, sha3: &[u8; 32]) -> Option<Vec<u8>> {
        self.clock += 1;
        let clock = self.clock;
        self.images.get_mut(sha3).map(|(bytes, used)| {
            *used = clock;
            bytes.clone()
        })
    }

    /// Whether the image is cached.
    #[must_use]
    pub fn has(&self, sha3: &[u8; 32]) -> bool {
        self.images.contains_key(sha3)
    }

    /// Keeps `bytes` if they hash to `sha3`; `false` (and nothing kept) otherwise.
    pub fn put(&mut self, sha3: &[u8; 32], bytes: Vec<u8>) -> bool {
        if content_hash(&bytes) != *sha3 {
            return false;
        }
        if self.images.contains_key(sha3) || bytes.len() > self.cap {
            return true;
        }
        while self.bytes + bytes.len() > self.cap {
            let Some(oldest) = self
                .images
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some((b, _)) = self.images.remove(&oldest) {
                self.bytes -= b.len();
            }
        }
        self.clock += 1;
        self.bytes += bytes.len();
        self.images.insert(*sha3, (bytes, self.clock));
        true
    }

    /// Bytes held.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        self.bytes
    }
}
