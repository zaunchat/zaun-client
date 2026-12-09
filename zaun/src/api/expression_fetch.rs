//! Custom emoji and sticker images by hash (specification §8.16): from the client's bounded
//! cache, or fetched from the host and checked against the hash: inline (several small images
//! per answer, a mid-sized one in pieces), or, over `INLINE_MAX`, as a SimpleX file from the
//! host's one upload to the file servers.

use zaun_community_protocol::command::expression::{Fetch, Fetched};
use zaun_community_protocol::expression::{FETCH_HASHES, INLINE_MAX};

use crate::driver::Request;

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
        let (big, small): (Vec<_>, Vec<_>) = hashes
            .iter()
            .map(|h| (*h, self.image_size(h)))
            .partition(|(_, size)| size.is_some_and(|s| s > INLINE_MAX));
        for (h, size) in big {
            arrived += usize::from(self.fetch_file(h, size)?);
        }
        // Answered as files though asked inline: the cache did not know they were big.
        let mut late: Vec<[u8; 32]> = Vec::new();
        let mut queue: Vec<([u8; 32], u64)> = small.into_iter().map(|(h, _)| (h, 0)).collect();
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
            for f in &answer.files {
                if let Ok(h) = <[u8; 32]>::try_from(f.as_slice())
                    && !late.contains(&h)
                {
                    late.push(h);
                }
            }
            // Hashes past the answer's budget: asked for again.
            for (h, _) in &batch {
                let done = answer.parts.iter().any(|p| p.sha3_256 == h)
                    || answer.missing.iter().any(|m| m == h)
                    || answer.files.iter().any(|f| f == h);
                if !done {
                    queue.push((*h, 0));
                }
            }
        }
        for h in late {
            arrived += usize::from(self.fetch_file(h, self.image_size(&h))?);
        }
        Ok(arrived)
    }

    /// The size of image `sha3` as the catalogue or a member's avatar says, if either has it.
    fn image_size(&self, sha3: &[u8; 32]) -> Option<u64> {
        self.read(|c| c.image_size(sha3)).flatten()
    }

    /// Fetches a big image as the host's file: the client waits for it before asking, so
    /// the offer that follows the answer is accepted. `size` as the cache says, if it knows.
    /// `true` when it arrived.
    fn fetch_file(&self, sha3: [u8; 32], size: Option<u64>) -> Result<bool> {
        let (reply, answer) = crossbeam_channel::bounded(1);
        let community = self.id;
        self.client.tell(Request::ExpectImage {
            community,
            sha3,
            size,
            reply,
        })?;
        let body = Fetch {
            hashes: vec![sha3.to_vec()],
            offset: None,
        };
        let fetched: Result<Fetched> = self.client.command(community, None, body);
        let coming = fetched
            .as_ref()
            .is_ok_and(|f| f.files.iter().any(|h| h == &sha3));
        if !coming {
            let _ = self.client.tell(Request::ForgetImage(sha3));
            return fetched.map(|_| false);
        }
        match answer.recv_timeout(self.client.transfer_timeout()) {
            Ok(bytes) => Ok(self.client.image_cache().put(&sha3, bytes?)),
            Err(_) => {
                let _ = self.client.tell(Request::ForgetImage(sha3));
                Err(Error::Timeout("the image"))
            }
        }
    }
}
