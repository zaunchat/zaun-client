//! Custom emoji and sticker images by hash (specification §8.16): from the client's bounded
//! cache, or fetched inline from the host (several small images per answer, a large one in
//! pieces) and checked against the hash.

use zaun_community_protocol::command::expression::{Fetch, Fetched};
use zaun_community_protocol::expression::FETCH_HASHES;

use crate::error::{Error, Result};
use crate::expressions::Pieces;
use crate::objects::Community;

impl Community {
    /// The image with SHA3-256 `sha3`: from the cache, or fetched from the host and cached.
    ///
    /// # Errors
    /// [`Error::Transfer`] when the host has no such image here; the host's refusal.
    pub fn expression_bytes(&self, sha3: &[u8; 32]) -> Result<Vec<u8>> {
        if let Some(bytes) = self.client.image_cache().get(sha3) {
            return Ok(bytes);
        }
        self.fetch_images(&[*sha3])?;
        self.client
            .image_cache()
            .get(sha3)
            .ok_or(Error::Transfer("the host has no such image"))
    }

    /// Fetches every catalogue image the cache does not hold (an idle-time prefetch);
    /// returns how many arrived.
    ///
    /// # Errors
    /// The host's refusal of a fetch.
    pub fn prefetch_expressions(&self) -> Result<usize> {
        let wanted: Vec<[u8; 32]> = self
            .expressions()
            .iter()
            .filter_map(|e| e.sha3_256.as_slice().try_into().ok())
            .filter(|h| !self.client.image_cache().has(h))
            .collect();
        self.fetch_images(&wanted)
    }

    /// Fetches `hashes` (in requests of at most 32, pieces continued by offset) into the
    /// cache; returns how many arrived.
    fn fetch_images(&self, hashes: &[[u8; 32]]) -> Result<usize> {
        let mut pieces = Pieces::default();
        let mut arrived = 0;
        let mut queue: Vec<([u8; 32], u64)> = hashes.iter().map(|h| (*h, 0)).collect();
        while !queue.is_empty() {
            let batch: Vec<([u8; 32], u64)> = match queue.iter().position(|(_, o)| *o > 0) {
                Some(i) => vec![queue.remove(i)],
                None => queue.drain(..queue.len().min(FETCH_HASHES)).collect(),
            };
            let offset = batch.first().map(|(_, o)| *o).filter(|o| *o > 0);
            let body = Fetch {
                hashes: batch.iter().map(|(h, _)| h.to_vec()).collect(),
                offset,
            };
            let answer: Fetched = self.client.command(self.id, None, body)?;
            let taken = pieces.take(&answer);
            for (hash, bytes) in taken.whole {
                if self.client.image_cache().put(&hash, bytes) {
                    arrived += 1;
                }
            }
            queue.extend(taken.more);
            // Hashes past the answer's budget: asked for again.
            for (h, _) in &batch {
                let done = answer.parts.iter().any(|p| p.sha3_256 == h)
                    || answer.missing.iter().any(|m| m == h);
                if !done {
                    queue.push((*h, 0));
                }
            }
        }
        Ok(arrived)
    }
}
