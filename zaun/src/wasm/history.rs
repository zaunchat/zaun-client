//! A window of history for JS: about `limit` messages around a sequence (`historyAround`), to
//! open a channel at a search hit or a reply, walked as the native client walks it.

use wasm_bindgen::prelude::*;
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::client::ZaunClient;
use super::convert::{failure, plain};
use crate::around::Around;

#[wasm_bindgen(typescript_custom_section)]
const HISTORY_TS: &str = r#"
/** `historyAround`'s answer: messages oldest first (the protocol's message objects), whether
 * more exist before the first (`history(…, before = first.sequence)`) and after the last
 * (`history(…, null, limit, last.sequence)`), the member's floor (nothing at or below it can
 * be read), and whether the sequence asked for is among them (not deleted, not below the
 * floor). */
export interface HistoryWindow {
  messages: any[];
  has_more_before: boolean;
  has_more_after: boolean;
  floor: number;
  found: boolean;
}
"#;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// About `limit` messages (2 to 100) of `channel` around sequence `sequence`, oldest
    /// first: half at and below it, the rest above, and more below when the channel ends
    /// sooner. A target at or below the member's floor (or deleted) is not `found`; the window
    /// then starts at the oldest message the member may read. Pages the host cuts short are
    /// continued (at most 8 pages).
    #[wasm_bindgen(js_name = historyAround, unchecked_return_type = "Promise<HistoryWindow>")]
    pub fn history_around(
        &self,
        community: &str,
        channel: &str,
        sequence: f64,
        limit: u32,
    ) -> js_sys::Promise {
        let ids = CommunityId::from_b64(community)
            .map_err(|_| failure("bad_argument", "community is not a valid id"))
            .and_then(|c| {
                let ch = ChannelId::from_b64(channel)
                    .map_err(|_| failure("bad_argument", "channel is not a valid id"))?;
                Ok((c, ch))
            });
        let (c, ch) = match ids {
            Ok(ids) => ids,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        if !(sequence.is_finite() && sequence >= 0.0 && sequence.fract() == 0.0) {
            return js_sys::Promise::reject(&failure(
                "bad_argument",
                "sequence is not a whole number",
            ));
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a whole, non-negative sequence"
        )]
        let target = sequence as u64;
        let shared = std::rc::Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let mut walk = Around::new(target, limit);
            while let Some(page) = walk.next() {
                let mut got = shared.command(c, Some(ch), page).await?;
                shared.e2ee.open_history(c, &mut got);
                walk.take(got);
            }
            Ok(plain(&walk.finish()))
        })
    }
}
