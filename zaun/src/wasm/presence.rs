//! Presence for JS: set this member's status and activity everywhere; the cache's
//! `presences` (in `community(id)`) and `member.status.set` cover the rest.

use serde_json::Value;
use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::object::Activity;
use zaun_community_protocol::command::signal::PresenceStatus;

use super::client::ZaunClient;
use super::convert::from_js;
use crate::driver::Request;

#[wasm_bindgen(typescript_custom_section)]
const PRESENCE_TS: &str = r#"
/** A presence status a client sets (`invisible`: everyone else sees `offline`). */
export type PresenceStatus = "online" | "idle" | "dnd" | "invisible";
/** What a member is doing (specification §10.5). */
export interface Activity {
  type: "playing" | "streaming" | "listening" | "watching" | "competing" | "custom";
  name: string;
  details?: string;
  state?: string;
  /** streaming only: an https link, opened only after the reader confirms */
  url?: string;
  started_at?: number;
  /** custom only */
  emoji?: string;
}
"#;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Sets this member's status and activity in every community; `false` when `status` or
    /// `activity` is not valid. The host shows at most one change per 3 s; the latest wins.
    #[wasm_bindgen(js_name = setPresence)]
    pub fn set_presence(
        &self,
        #[wasm_bindgen(unchecked_param_type = "PresenceStatus")] status: &str,
        #[wasm_bindgen(unchecked_param_type = "Activity | null | undefined")] activity: JsValue,
    ) -> bool {
        let status: Option<PresenceStatus> =
            serde_json::from_value(serde_json::json!({ "t": status })).ok();
        let activity = match from_js(&activity) {
            Value::Null => Ok(None),
            v => serde_json::from_value::<Activity>(v).map(Some),
        };
        let (Some(status), Ok(activity)) = (status, activity) else {
            return false;
        };
        if activity.as_ref().is_some_and(|a| a.check().is_err()) {
            return false;
        }
        self.shared
            .tell_driver(Request::Presence { status, activity });
        true
    }
}
