//! A community's connection in JS: its details, and a repair now (`driver/repair.rs`).

use wasm_bindgen::prelude::*;
use zaun_community_protocol::ids::CommunityId;

use super::client::{ZaunClient, id};
use super::convert::to_js;
use crate::driver::Request;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Repairs `community`'s connection now: a new ratchet with its host (SimpleX's "fix
    /// connection", forced), then a new hello. `connectionRepairing` follows, and
    /// `connectionRepaired` once the welcome verifies.
    ///
    /// # Errors
    /// A malformed id.
    #[wasm_bindgen(js_name = repairConnection, unchecked_return_type = "Promise<void>")]
    pub fn repair_connection(&self, community: &str) -> Result<js_sys::Promise, JsValue> {
        let community: CommunityId = id(community, "community")?;
        let wait = self.shared.timeout_ms;
        Ok(self.shared.ask(
            |reply| Request::Repair { community, reply },
            |()| Ok(JsValue::UNDEFINED),
            wait,
            "the repair",
        ))
    }

    /// How `community`'s connection is doing (`ConnectionDetails`), or `null` without one.
    ///
    /// # Errors
    /// A malformed id.
    #[wasm_bindgen(js_name = connectionDetails)]
    pub fn connection_details(&self, community: &str) -> Result<JsValue, JsValue> {
        let community: CommunityId = id(community, "community")?;
        let Ok(driver) = self.shared.driver.try_borrow() else {
            return Ok(JsValue::NULL);
        };
        let details = driver.as_ref().and_then(|d| d.details(community));
        Ok(details.map_or(JsValue::NULL, |d| {
            to_js(&serde_json::to_value(d).unwrap_or_default())
        }))
    }
}
