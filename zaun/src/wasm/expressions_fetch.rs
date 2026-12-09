//! Custom emoji and sticker images for JS by hash (specification §8.16): from the bounded
//! image cache, or fetched from the host inline (several small images per answer, a large
//! sticker in pieces) and checked against the hash. A web app may keep the bytes itself (they
//! never change under their hash) and hand them back with `cacheExpressionBytes`.

use std::rc::Rc;

use wasm_bindgen::prelude::*;
use zaun_community_protocol::b64;
use zaun_community_protocol::command::expression::Fetch;
use zaun_community_protocol::expression::{FETCH_HASHES, INLINE_MAX};
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure};
use super::shared::Shared;
use crate::error::Error;
use crate::expressions::Pieces;

fn hash_of(text: &str) -> Result<[u8; 32], JsValue> {
    b64::decode_array(text).map_err(|_| failure("bad_argument", "not a SHA3-256 in base64url"))
}

/// Fetches `hashes` into the cache; resolves with how many arrived.
async fn fetch(
    shared: Rc<Shared>,
    c: CommunityId,
    hashes: Vec<[u8; 32]>,
) -> Result<usize, JsValue> {
    let mut pieces = Pieces::default();
    let mut arrived = 0;
    let mut queue: Vec<([u8; 32], u64)> = Vec::new();
    for h in hashes {
        match super::expressions_file::size_of(&shared, c, &h).filter(|s| *s > INLINE_MAX) {
            Some(size) => {
                arrived += usize::from(
                    super::expressions_file::fetch_file(Rc::clone(&shared), c, h, Some(size))
                        .await?,
                )
            }
            None => queue.push((h, 0)),
        }
    }
    // Answered as files though asked inline: the cache did not know they were big.
    let mut late: Vec<[u8; 32]> = Vec::new();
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
        let answer = shared.command(c, None, body).await?;
        let taken = pieces.take(&answer);
        for (hash, bytes) in taken.whole {
            if shared.images.borrow_mut().put(&hash, bytes) {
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
        let size = super::expressions_file::size_of(&shared, c, &h);
        arrived +=
            usize::from(super::expressions_file::fetch_file(Rc::clone(&shared), c, h, size).await?);
    }
    Ok(arrived)
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// The image with SHA3-256 `hash` (base64url, an `Expression`'s `sha3_256`): from the
    /// cache, or fetched from the community's host and cached.
    #[wasm_bindgen(js_name = expressionBytes, unchecked_return_type = "Promise<Uint8Array>")]
    pub fn expression_bytes(&self, community: &str, hash: &str) -> js_sys::Promise {
        let wanted = CommunityId::from_b64(community)
            .map_err(|_| failure("bad_argument", "community is not a valid id"))
            .and_then(|c| Ok((c, hash_of(hash)?)));
        let (c, h) = match wanted {
            Ok(w) => w,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            if let Some(bytes) = shared.images.borrow_mut().get(&h) {
                return Ok(js_sys::Uint8Array::from(bytes.as_slice()).into());
            }
            fetch(Rc::clone(&shared), c, vec![h]).await?;
            let got = shared.images.borrow_mut().get(&h);
            got.map(|b| js_sys::Uint8Array::from(b.as_slice()).into())
                .ok_or_else(|| error(&Error::Transfer("the host has no such image")))
        })
    }

    /// The image if the cache holds it, at once (`undefined` otherwise): for a first paint.
    #[wasm_bindgen(js_name = cachedExpressionBytes)]
    pub fn cached_expression_bytes(&self, hash: &str) -> Option<Vec<u8>> {
        let h = hash_of(hash).ok()?;
        self.shared.images.borrow_mut().get(&h)
    }

    /// Puts bytes the app kept (say in IndexedDB) back in the cache; `false` when they do not
    /// hash to `hash`.
    #[wasm_bindgen(js_name = cacheExpressionBytes)]
    pub fn cache_expression_bytes(&self, hash: &str, bytes: Vec<u8>) -> bool {
        hash_of(hash).is_ok_and(|h| self.shared.images.borrow_mut().put(&h, bytes))
    }

    /// Fetches every image of the community's catalogue the cache does not hold (call it when
    /// idle); resolves with how many arrived.
    #[wasm_bindgen(js_name = prefetchExpressions, unchecked_return_type = "Promise<number>")]
    pub fn prefetch_expressions(&self, community: &str) -> js_sys::Promise {
        let Ok(c) = CommunityId::from_b64(community) else {
            return js_sys::Promise::reject(&failure(
                "bad_argument",
                "community is not a valid id",
            ));
        };
        let wanted: Vec<[u8; 32]> = (self.shared.cache.lock().ok())
            .and_then(|cache| {
                cache.get(&c).map(|d| {
                    d.expressions
                        .values()
                        .filter_map(|e| e.sha3_256.as_slice().try_into().ok())
                        .collect()
                })
            })
            .unwrap_or_default();
        let wanted: Vec<[u8; 32]> = wanted
            .into_iter()
            .filter(|h| !self.shared.images.borrow().has(h))
            .collect();
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let n = fetch(shared, c, wanted).await?;
            Ok(JsValue::from(n as u32))
        })
    }
}
