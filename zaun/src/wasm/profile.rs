//! Profiles for JS (specification §8.3 "Profiles", §8.1 "Community pictures"): this member's
//! bio, banner and banner focus, and the community's icon, banner and banner focus. Each call
//! sends the image's pieces (when there is one) and the command that sets it together, and
//! settles with the command's answer: the member object, or `{profile}` for the community.

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure, plain};
use crate::expressions::{PreparedAvatar, prepare_avatar, prepare_banner};

/// The community id, or the rejection to answer with.
fn community(id: &str) -> Result<CommunityId, JsValue> {
    CommunityId::from_b64(id).map_err(|_| failure("bad_argument", "community is not a valid id"))
}

/// A focus as JSON: `null` returns it to the middle.
fn focus_json(focus: Option<u8>) -> Value {
    focus.map_or(Value::Null, Value::from)
}

/// Sends `p`'s pieces as `upload` (with `slot` when given), then `name` with `body`; settles
/// with `name`'s answer.
fn upload_then(
    client: &ZaunClient,
    c: CommunityId,
    upload: (&str, Option<&str>),
    p: Option<&PreparedAvatar>,
    name: &str,
    body: Value,
) -> js_sys::Promise {
    let all = js_sys::Array::new();
    if let Some(p) = p {
        for (i, piece) in p.bytes.chunks(UPLOAD_CHUNK_MAX).enumerate() {
            let mut piece = json!({"sha3_256": p.image.sha3_256, "size": p.bytes.len(),
                    "offset": i * UPLOAD_CHUNK_MAX,
                    "data": zaun_community_protocol::b64::encode(piece)});
            if let Some(slot) = upload.1 {
                piece["slot"] = json!(slot);
            }
            all.push(&super::client::named(
                &client.shared,
                c,
                None,
                upload.0,
                piece,
            ));
        }
    }
    let last = super::client::named(&client.shared, c, None, name, body);
    all.push(&last);
    wasm_bindgen_futures::future_to_promise(async move {
        wasm_bindgen_futures::JsFuture::from(js_sys::Promise::all(&all)).await?;
        wasm_bindgen_futures::JsFuture::from(last).await
    })
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Strips metadata and validates a banner (3:1) before any upload: `{mime, sha3_256,
    /// width, height, animated, bytes}`.
    #[wasm_bindgen(js_name = prepareBannerImage)]
    pub fn prepare_banner_image(&self, bytes: &[u8], mime: &str) -> Result<JsValue, JsValue> {
        let p = prepare_banner(bytes, mime).map_err(|e| error(&e))?;
        let out = plain(&p.image);
        js_sys::Reflect::set(
            &out,
            &"bytes".into(),
            &js_sys::Uint8Array::from(p.bytes.as_slice()),
        )?;
        Ok(out)
    }

    /// Sets this member's bio (trimmed; empty or `null` removes it). Settles with the member.
    #[wasm_bindgen(js_name = setBio)]
    pub fn set_bio(&self, community_id: &str, bio: Option<String>) -> js_sys::Promise {
        let c = match community(community_id) {
            Ok(c) => c,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let bio = bio.map(|b| b.trim().to_owned()).filter(|b| !b.is_empty());
        if let Some(Err(why)) = bio
            .as_deref()
            .map(zaun_community_protocol::limits::check_bio)
        {
            return js_sys::Promise::reject(&failure("bad_argument", format!("bio: {why}")));
        }
        upload_then(
            self,
            c,
            ("member.banner.upload", None),
            None,
            "member.profile.set",
            json!({ "bio": bio }),
        )
    }

    /// Uploads a banner and sets it with its focus (0–100, `undefined`: the middle), or
    /// removes it with `null` bytes. Settles with the member.
    #[wasm_bindgen(js_name = setBanner)]
    pub fn set_banner(
        &self,
        community_id: &str,
        bytes: Option<Vec<u8>>,
        mime: Option<String>,
        focus: Option<u8>,
    ) -> js_sys::Promise {
        let wanted = community(community_id).and_then(|c| {
            let p = bytes
                .map(|b| prepare_banner(&b, mime.as_deref().unwrap_or_default()))
                .transpose()
                .map_err(|e| error(&e))?;
            Ok((c, p))
        });
        let (c, p) = match wanted {
            Ok(w) => w,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let mut body = json!({ "banner": p.as_ref().map(|p| &p.image) });
        if let (Some(_), Some(f)) = (&p, focus) {
            body["banner_focus"] = json!(f);
        }
        upload_then(
            self,
            c,
            ("member.banner.upload", None),
            p.as_ref(),
            "member.profile.set",
            body,
        )
    }

    /// Moves this member's banner's focus (0 top – 100 bottom; `null`: the middle) without a
    /// new upload. Settles with the member; refused (`CONFLICT`) without a banner.
    #[wasm_bindgen(js_name = setBannerFocus)]
    pub fn set_banner_focus(&self, community_id: &str, focus: Option<u8>) -> js_sys::Promise {
        match community(community_id) {
            Ok(c) => upload_then(
                self,
                c,
                ("member.banner.upload", None),
                None,
                "member.profile.set",
                json!({ "banner_focus": focus_json(focus) }),
            ),
            Err(e) => js_sys::Promise::reject(&e),
        }
    }

    /// Uploads and sets the community's icon (square, an avatar's limits), or removes it with
    /// `null` bytes. Needs `MANAGE_COMMUNITY`. Settles with `{profile}`.
    #[wasm_bindgen(js_name = setCommunityIcon)]
    pub fn set_community_icon(
        &self,
        community_id: &str,
        bytes: Option<Vec<u8>>,
        mime: Option<String>,
    ) -> js_sys::Promise {
        let wanted = community(community_id).and_then(|c| {
            let p = bytes
                .map(|b| prepare_avatar(&b, mime.as_deref().unwrap_or_default()))
                .transpose()
                .map_err(|e| error(&e))?;
            Ok((c, p))
        });
        let (c, p) = match wanted {
            Ok(w) => w,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let body = json!({ "icon": p.as_ref().map(|p| &p.image) });
        upload_then(
            self,
            c,
            ("community.picture.upload", Some("icon")),
            p.as_ref(),
            "community.update",
            body,
        )
    }

    /// Uploads and sets the community's banner (3:1) with its focus, or removes it with `null`
    /// bytes. Needs `MANAGE_COMMUNITY`. Settles with `{profile}`.
    #[wasm_bindgen(js_name = setCommunityBanner)]
    pub fn set_community_banner(
        &self,
        community_id: &str,
        bytes: Option<Vec<u8>>,
        mime: Option<String>,
        focus: Option<u8>,
    ) -> js_sys::Promise {
        let wanted = community(community_id).and_then(|c| {
            let p = bytes
                .map(|b| prepare_banner(&b, mime.as_deref().unwrap_or_default()))
                .transpose()
                .map_err(|e| error(&e))?;
            Ok((c, p))
        });
        let (c, p) = match wanted {
            Ok(w) => w,
            Err(e) => return js_sys::Promise::reject(&e),
        };
        let mut body = json!({ "banner": p.as_ref().map(|p| &p.image) });
        if let (Some(_), Some(f)) = (&p, focus) {
            body["banner_focus"] = json!(f);
        }
        upload_then(
            self,
            c,
            ("community.picture.upload", Some("banner")),
            p.as_ref(),
            "community.update",
            body,
        )
    }

    /// Moves the community banner's focus (`null`: the middle) without a new upload. Settles
    /// with `{profile}`.
    #[wasm_bindgen(js_name = setCommunityBannerFocus)]
    pub fn set_community_banner_focus(
        &self,
        community_id: &str,
        focus: Option<u8>,
    ) -> js_sys::Promise {
        match community(community_id) {
            Ok(c) => upload_then(
                self,
                c,
                ("community.picture.upload", None),
                None,
                "community.update",
                json!({ "banner_focus": focus_json(focus) }),
            ),
            Err(e) => js_sys::Promise::reject(&e),
        }
    }
}
