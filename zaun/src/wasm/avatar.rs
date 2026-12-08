//! Member avatar preparation and upload for JS (specification §8.3).

use serde_json::json;
use wasm_bindgen::prelude::*;
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure, plain};
use crate::expressions::prepare_avatar;

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Strips metadata and validates an avatar before any upload.
    #[wasm_bindgen(js_name = prepareAvatarImage)]
    pub fn prepare_avatar_image(&self, bytes: &[u8], mime: &str) -> Result<JsValue, JsValue> {
        let p = prepare_avatar(bytes, mime).map_err(|e| error(&e))?;
        let out = plain(&p.image);
        js_sys::Reflect::set(
            &out,
            &"bytes".into(),
            &js_sys::Uint8Array::from(p.bytes.as_slice()),
        )?;
        Ok(out)
    }

    /// Uploads the prepared avatar and sets it, or removes it with `null` bytes.
    #[wasm_bindgen(js_name = setAvatar)]
    pub fn set_avatar(
        &self,
        community: &str,
        bytes: Option<Vec<u8>>,
        mime: Option<String>,
    ) -> js_sys::Promise {
        let wanted = CommunityId::from_b64(community)
            .map_err(|_| failure("bad_argument", "community is not a valid id"))
            .and_then(|c| {
                let p = bytes
                    .map(|b| prepare_avatar(&b, mime.as_deref().unwrap_or_default()))
                    .transpose()
                    .map_err(|e| error(&e))?;
                Ok((c, p))
            });
        let (c, prepared) = match wanted {
            Ok(p) => p,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let all = js_sys::Array::new();
        if let Some(p) = &prepared {
            for (i, piece) in p.bytes.chunks(UPLOAD_CHUNK_MAX).enumerate() {
                all.push(&super::client::named(
                    &self.shared,
                    c,
                    None,
                    "member.avatar.upload",
                    json!({"sha3_256": p.image.sha3_256, "size": p.bytes.len(),
                        "offset": i * UPLOAD_CHUNK_MAX,
                        "data": zaun_community_protocol::b64::encode(piece)}),
                ));
            }
        }
        let set = super::client::named(
            &self.shared,
            c,
            None,
            "member.avatar.set",
            json!({"image": prepared.map(|p| p.image)}),
        );
        all.push(&set);
        wasm_bindgen_futures::future_to_promise(async move {
            wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&all)).await?;
            wasm_bindgen_futures::JsFuture::from(set).await
        })
    }
}
