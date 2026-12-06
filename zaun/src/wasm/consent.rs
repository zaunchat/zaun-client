//! Voice consent in JS (specification §8.12, "Consent"): the question to ask before joining
//! voice under a host's `ice_policy`, behind `voiceConsentText` in `js/api.mjs`.

use wasm_bindgen::prelude::wasm_bindgen;
use zaun_community_protocol::command::object::IcePolicy;

/// The question for `policy` (`"relay"`, `"all"` or `"direct"`); `undefined` for another.
#[wasm_bindgen(js_name = voiceConsentText)]
#[must_use]
pub fn voice_consent_text(policy: &str) -> Option<String> {
    let policy: IcePolicy =
        serde_json::from_value(serde_json::Value::String(policy.to_owned())).ok()?;
    Some(crate::voice::consent::consent_text(policy).to_owned())
}
