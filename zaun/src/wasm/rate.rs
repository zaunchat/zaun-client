//! Rate limits for JS: the holds in force (`rateLimits`), as the `rateLimited` and
//! `rateLimitCleared` events carry them.

use wasm_bindgen::prelude::*;

use super::client::{ZaunClient, id};
use super::convert::to_js;

#[wasm_bindgen(typescript_custom_section)]
const RATE_TS: &str = r#"
/** Whose budget a rate limit counts. */
export type RateScope = "connection" | "member" | "invite" | "channel" | "community" | "host";
/** Why a hold is in force, when the host said more than "a budget ran out". */
export type RateReason = "duplicate" | "cooldown" | "overload" | "slowmode";
/** A rate limit holding commands back: the host refused one for now, slowmode, or this client
 * paces itself under the host's budgets. What it holds waits in the client and goes, in order,
 * once `until` (ms since the epoch) passes. `channel`: for a channel-scope limit or slowmode.
 * `category`: the budget (`"messages"`, `"reactions"`, …), `null` when the host named none.
 * `command`: the command refused or held; `pending`: the outbox post it holds, if any. */
export interface RateHold {
  community: string;
  channel: string | null;
  scope: RateScope;
  category: string | null;
  reason: RateReason | null;
  until: number;
  command: string;
  pending: number | null;
}
"#;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// The holds in force now, of `community` (an id) or of every community.
    #[wasm_bindgen(js_name = rateLimits, unchecked_return_type = "RateHold[]")]
    pub fn rate_limits(&self, community: Option<String>) -> Result<JsValue, JsValue> {
        let community = community
            .map(|c| id::<zaun_community_protocol::ids::CommunityId>(&c, "community"))
            .transpose()?;
        let Ok(driver) = self.shared.driver.try_borrow() else {
            return Ok(to_js(&serde_json::Value::Array(Vec::new())));
        };
        let holds = driver
            .as_ref()
            .map(|d| d.rate.holds.of(community))
            .unwrap_or_default();
        Ok(to_js(&serde_json::to_value(holds).unwrap_or_default()))
    }
}
