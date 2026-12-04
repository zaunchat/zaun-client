//! Bot registries in JS: the raw exports behind `verifyCatalog`, `verifyHistory`,
//! `inspectPackage` and `registryKeyId` in `js/api.mjs`. Each answers JSON and never throws.

use serde::Serialize;
use wasm_bindgen::prelude::wasm_bindgen;
use zaun_registry::{Diagnostic, ErrorCode};

use crate::registry::{self, CatalogCheck, HistoryCheck};

/// `verifyCatalog`'s raw form: `pinned` holds base64url public keys, `now_secs` is Unix time
/// in seconds and `seen` the JSON of the `seen` an earlier success returned.
#[wasm_bindgen(js_name = registryVerifyCatalog)]
#[must_use]
pub fn registry_verify_catalog(
    bytes: &[u8],
    sig: &str,
    pinned: Vec<String>,
    now_secs: f64,
    seen: Option<String>,
) -> String {
    let check = match whole(now_secs) {
        Some(now) => registry::verify_catalog(bytes, sig, &pinned, now, seen.as_deref()),
        None => CatalogCheck::failed(bad_clock()),
    };
    json(&check)
}

/// `verifyHistory`'s raw form: the catalog is verified first, then the history of `app_id`.
#[wasm_bindgen(js_name = registryVerifyHistory)]
#[must_use]
pub fn registry_verify_history(
    catalog: &[u8],
    sig: &str,
    pinned: Vec<String>,
    now_secs: f64,
    app_id: &str,
    bytes: &[u8],
) -> String {
    let check = match whole(now_secs) {
        Some(now) => registry::verify_history(catalog, sig, &pinned, now, app_id, bytes),
        None => HistoryCheck::failed(bad_clock()),
    };
    json(&check)
}

/// `inspectPackage`'s raw form.
#[wasm_bindgen(js_name = registryInspectPackage)]
#[must_use]
pub fn registry_inspect_package(bytes: &[u8]) -> String {
    json(&registry::inspect_package(bytes))
}

/// `registryKeyId`'s raw form.
#[wasm_bindgen(js_name = registryKeyId)]
#[must_use]
pub fn registry_key_id(key: &str) -> String {
    json(&registry::key_id(key))
}

/// The failure for a time that is not a whole number of seconds.
fn bad_clock() -> Diagnostic {
    Diagnostic::error(ErrorCode::CatalogFuture, "no valid current time was given")
        .with_hint("Pass the current Unix time in seconds.")
}

/// A whole, non-negative number of seconds that JavaScript holds exactly.
fn whole(secs: f64) -> Option<u64> {
    let secs = secs.floor();
    // 2^53: every larger number loses precision in JavaScript.
    (secs.is_finite() && (0.0..9_007_199_254_740_992.0).contains(&secs)).then(|| {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = secs as u64;
        whole
    })
}

/// Serialises a report. It cannot fail for these types; the fallback is still a report.
fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| {
        r#"{"ok":false,"errors":[{"code":"E-PARSE","message":"the report could not be written","hint":"","severity":"error"}]}"#.to_owned()
    })
}
