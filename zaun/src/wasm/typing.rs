//! Typing for JS: say this member is typing, read who else is (named or only how many).

use wasm_bindgen::prelude::*;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::model::TypingMode;

use super::client::ZaunClient;
use super::convert::plain;
use crate::driver::Request;

#[wasm_bindgen(typescript_custom_section)]
const TYPING_TS: &str = r#"
/** A channel's typing setting (specification §10.5). */
export type TypingMode = "named" | "anonymous" | "off";
/** Who else is typing: members in a named channel, or only how many (3 = three or more). */
export type TypingNow =
  | { kind: "named"; member_ids: string[] }
  | { kind: "anonymous"; count: 1 | 2 | 3 };
"#;

fn ids(community: &str, channel: &str) -> Option<(CommunityId, ChannelId)> {
    let c = serde_json::from_value(serde_json::Value::String(community.to_owned())).ok()?;
    let ch = serde_json::from_value(serde_json::Value::String(channel.to_owned())).ok()?;
    Some((c, ch))
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Tells the host this member is typing in `channel`; `false` (nothing sent) when the
    /// channel's typing is `off` or the ids are not valid. The host forwards at most one per
    /// member per channel per 3 s, so calling it on every keystroke is fine.
    #[wasm_bindgen(js_name = startTyping)]
    pub fn start_typing(&self, community: &str, channel: &str) -> bool {
        let Some((c, ch)) = ids(community, channel) else {
            return false;
        };
        if self.mode(c, ch) == TypingMode::Off {
            return false;
        }
        self.shared.tell_driver(Request::Typing {
            community: c,
            channel: ch,
        });
        true
    }

    /// Tells the host this member stopped typing in `channel`: call it when the draft becomes
    /// empty or the composer loses focus (a sent message ends it on its own). `false` when
    /// the ids are not valid; nothing goes unless `startTyping` went lately.
    #[wasm_bindgen(js_name = stopTyping)]
    pub fn stop_typing(&self, community: &str, channel: &str) -> bool {
        let Some((c, ch)) = ids(community, channel) else {
            return false;
        };
        self.shared.tell_driver(Request::StopTyping {
            community: c,
            channel: ch,
        });
        true
    }

    /// Tells `community`'s host which channel this client views (`null`: none, say while the
    /// page is hidden); the host forwards typing only to members viewing the channel. `false`
    /// when an id is not valid. The latest view per community is said again after each
    /// reconnection.
    #[wasm_bindgen(js_name = setViewing)]
    pub fn set_viewing(&self, community: &str, channel: Option<String>) -> bool {
        let Ok(c) = serde_json::from_value::<CommunityId>(community.into()) else {
            return false;
        };
        let channel = match channel {
            None => None,
            Some(id) => match serde_json::from_value::<ChannelId>(id.into()) {
                Ok(ch) => Some(ch),
                Err(_) => return false,
            },
        };
        self.shared.tell_driver(Request::Viewing {
            community: c,
            channel,
        });
        true
    }

    /// Who else is typing in `channel` now: `{ kind: "named", member_ids }` or
    /// `{ kind: "anonymous", count }` (3 means "three or more"), or `null`.
    #[wasm_bindgen(unchecked_return_type = "TypingNow | null")]
    pub fn typing(&self, community: &str, channel: &str) -> JsValue {
        let Some((c, ch)) = ids(community, channel) else {
            return JsValue::NULL;
        };
        let now = u64::try_from(super::shared::wall_ms()).unwrap_or(0);
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .get(&c)
            .and_then(|d| d.typing_in(&ch, now))
            .map_or(JsValue::NULL, plain)
    }

    /// The channel's typing setting: `"named"`, `"anonymous"` or `"off"`.
    #[wasm_bindgen(js_name = typingMode, unchecked_return_type = "TypingMode")]
    pub fn typing_mode(&self, community: &str, channel: &str) -> String {
        let mode = ids(community, channel).map_or(TypingMode::Named, |(c, ch)| self.mode(c, ch));
        serde_json::to_value(mode)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "named".to_owned())
    }
}

impl ZaunClient {
    fn mode(&self, c: CommunityId, ch: ChannelId) -> TypingMode {
        self.shared
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(&c).map(|d| d.typing_mode(&ch)))
            .unwrap_or_default()
    }
}
