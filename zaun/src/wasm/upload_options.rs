//! An upload's options from JS: `{ keep, width, height, durationMs, preview }`, the preview a ThumbHash as a Uint8Array or base64url.

use wasm_bindgen::{JsCast, JsValue};
use zaun_community_protocol::command::object::MediaHints;

use super::convert::failure;
use crate::upload::UploadOptions;

#[wasm_bindgen::prelude::wasm_bindgen(typescript_custom_section)]
const UPLOAD_TS: &str = r#"
/** How `upload` puts a file up: relay-only by default (on the file servers until the host's
 * `relay_ttl_s` runs out), or `keep` (on the host for good, `KEEP_FILES`). A relay-only
 * `audio/*` or `video/*` file goes up in chunks cut for streaming (256 KiB first), so a reader
 * starts playing early. `width`, `height`,
 * `durationMs` and `preview` are hints for readers' placeholders, never checked against the
 * bytes: `width` and `height` in pixels (1 to 16384, together), `durationMs`, and `preview`,
 * a ThumbHash (1 to 64 bytes) the application computes from the decoded picture or poster. */
export interface UploadOptions {
  keep?: boolean;
  width?: number;
  height?: number;
  durationMs?: number;
  preview?: Uint8Array | string;
  /** Called as the file goes up with how many of its `total` bytes (the file's size) went
   * out, never less than before: a relay-only file first with `0`, then about every 1% as
   * its chunks leave, and with `sent == total` once it is on the file servers; a kept one
   * every 5% of its way to the host. The promise resolves later still (the host takes the
   * upload); a call that throws is reported and the upload goes on. */
  onProgress?: (sent: number, total: number) => void;
}
"#;

/// `options` as [`UploadOptions`]; `undefined` or `null` is a relay-only upload without hints.
/// The hints' bounds are the protocol's, checked with the rest of the upload.
pub(super) fn upload_options(options: &JsValue) -> Result<UploadOptions, JsValue> {
    if options.is_undefined() || options.is_null() {
        return Ok(UploadOptions::new());
    }
    let get = |key: &str| js_sys::Reflect::get(options, &key.into()).unwrap_or(JsValue::UNDEFINED);
    let keep = match get("keep") {
        v if v.is_undefined() || v.is_null() => false,
        v => v
            .as_bool()
            .ok_or_else(|| failure("bad_argument", "keep is not a boolean"))?,
    };
    let duration = match get("durationMs") {
        v if v.is_undefined() => get("duration_ms"),
        v => v,
    };
    let media = MediaHints {
        width: whole(&get("width"), "width")?,
        height: whole(&get("height"), "height")?,
        duration_ms: whole(&duration, "durationMs")?,
        preview: preview(&get("preview"))?,
    };
    Ok(UploadOptions::new().keep(keep).media(media))
}

/// `onProgress`, the function called with an upload's progress, or nothing.
pub(super) fn on_progress(options: &JsValue) -> Result<Option<js_sys::Function>, JsValue> {
    if options.is_undefined() || options.is_null() {
        return Ok(None);
    }
    match js_sys::Reflect::get(options, &"onProgress".into()).unwrap_or(JsValue::UNDEFINED) {
        v if v.is_undefined() || v.is_null() => Ok(None),
        v => v
            .dyn_into::<js_sys::Function>()
            .map(Some)
            .map_err(|_| failure("bad_argument", "onProgress is not a function")),
    }
}

/// A whole number of `u32`, or nothing.
fn whole(v: &JsValue, what: &str) -> Result<Option<u32>, JsValue> {
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    let bad = || failure("bad_argument", format!("{what} is not a whole number"));
    let n = v.as_f64().ok_or_else(bad)?;
    if n.fract() != 0.0 || !(0.0..=f64::from(u32::MAX)).contains(&n) {
        return Err(bad());
    }
    // Checked above: a whole number within u32.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "range checked"
    )]
    Ok(Some(n as u32))
}

/// A ThumbHash: a Uint8Array, or its base64url text as attachments carry it.
fn preview(v: &JsValue) -> Result<Option<Vec<u8>>, JsValue> {
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    if let Some(bytes) = v.dyn_ref::<js_sys::Uint8Array>() {
        return Ok(Some(bytes.to_vec()));
    }
    let text = v
        .as_string()
        .ok_or_else(|| failure("bad_argument", "preview is not a Uint8Array"))?;
    zaun_community_protocol::b64::decode(&text)
        .map(Some)
        .map_err(|_| failure("bad_argument", "preview is not base64url"))
}
