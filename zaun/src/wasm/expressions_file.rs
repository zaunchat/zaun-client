//! A big custom emoji or sticker image for JS (specification §8.16): over `INLINE_MAX`, the
//! host sends it as a SimpleX file from its one upload to the file servers.

use std::rc::Rc;

use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::expression::Fetch;
use zaun_community_protocol::ids::CommunityId;

use super::shared::Shared;
use crate::driver::Request;

/// The catalogue's size of image `sha3`.
pub(super) fn size_of(shared: &Shared, c: CommunityId, sha3: &[u8; 32]) -> Option<u64> {
    let cache = shared.cache.lock().ok()?;
    let data = cache.get(&c)?;
    data.expressions
        .values()
        .find(|e| e.sha3_256 == sha3)
        .map(|e| e.size)
}

/// Fetches a big image as the host's file (§8.16): the wait for it is registered before the
/// fetch, so the offer that follows the answer is accepted. `true` when it arrived.
pub(super) async fn fetch_file(
    shared: Rc<Shared>,
    c: CommunityId,
    sha3: [u8; 32],
    size: u64,
) -> Result<bool, JsValue> {
    let keep = Rc::clone(&shared);
    let arrived = shared.ask(
        move |reply| Request::ExpectImage {
            community: c,
            sha3,
            size,
            reply,
        },
        move |bytes: Vec<u8>| Ok(JsValue::from(keep.images.borrow_mut().put(&sha3, bytes))),
        shared.transfer_timeout_ms,
        "the image",
    );
    let body = Fetch {
        hashes: vec![sha3.to_vec()],
        offset: None,
    };
    let answer = shared.command(c, None, body).await;
    if !answer
        .as_ref()
        .is_ok_and(|a| a.files.iter().any(|h| h == &sha3))
    {
        // Not coming: the wait is dropped, and its promise settled here, never left unhandled.
        shared.tell_driver(Request::ForgetImage(sha3));
        let _ = wasm_bindgen_futures::JsFuture::from(arrived).await;
        return answer.map(|_| false);
    }
    let got = wasm_bindgen_futures::JsFuture::from(arrived).await?;
    Ok(got.as_bool().unwrap_or(false))
}
