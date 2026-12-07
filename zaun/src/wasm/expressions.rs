//! Custom emoji and stickers for JS (specification §8.16): preparing an image, creating,
//! renaming and deleting, and sticker messages. Uploads are in `expressions_upload.rs`, images
//! by hash in `expressions_fetch.rs`, text in `expressions_text.rs`.

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::ids::{ChannelId, CommunityId, ExpressionId};

use super::client::ZaunClient;
use super::convert::{error, failure};
use crate::expressions::prepare;

fn kind_of(kind: &str) -> Result<ExpressionKind, JsValue> {
    match kind {
        "emoji" => Ok(ExpressionKind::Emoji),
        "sticker" => Ok(ExpressionKind::Sticker),
        _ => Err(failure("bad_argument", "kind is emoji or sticker")),
    }
}

fn community_id(text: &str) -> Result<CommunityId, JsValue> {
    CommunityId::from_b64(text).map_err(|_| failure("bad_argument", "community is not a valid id"))
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// Strips an image's metadata and checks it as the host will for `kind` (`"emoji"`:
    /// PNG, GIF or WebP, ≤ 128×128, ≤ 64 KiB; `"sticker"`: ≤ 320×320, ≤ 512 KiB). Resize
    /// first (a canvas at the size, encoded as WebP or PNG); an animation is sent as it is.
    #[wasm_bindgen(js_name = prepareExpressionImage, unchecked_return_type = "PreparedImage")]
    pub fn prepare_expression_image(
        &self,
        kind: &str,
        bytes: Vec<u8>,
        mime: &str,
    ) -> Result<JsValue, JsValue> {
        let p = prepare(kind_of(kind)?, &bytes, mime).map_err(|e| error(&e))?;
        let out = js_sys::Object::new();
        let set = |k: &str, v: &JsValue| js_sys::Reflect::set(&out, &k.into(), v).map(|_| ());
        set(
            "bytes",
            &js_sys::Uint8Array::from(p.bytes.as_slice()).into(),
        )?;
        set("mime", &p.mime.into())?;
        set(
            "sha3_256",
            &zaun_community_protocol::b64::encode(&p.sha3_256).into(),
        )?;
        set("width", &p.info.width.into())?;
        set("height", &p.info.height.into())?;
        set("animated", &p.info.animated.into())?;
        Ok(out.into())
    }

    /// Creates a custom emoji (`MANAGE_EMOJIS`); the image is prepared first, and its pieces
    /// and the create go together. Resolves with the `Expression`.
    #[wasm_bindgen(js_name = createEmoji, unchecked_return_type = "Promise<Expression>")]
    pub fn create_emoji(
        &self,
        community: &str,
        name: &str,
        bytes: Vec<u8>,
        mime: &str,
    ) -> js_sys::Promise {
        self.create(
            community,
            ExpressionKind::Emoji,
            name,
            None,
            None,
            &bytes,
            mime,
        )
    }

    /// Creates a sticker (`MANAGE_EMOJIS`), with its related Unicode emoji `tag` if any
    /// (`null` or absent: none; zaun-host 0.7.1 and newer).
    #[wasm_bindgen(js_name = createSticker, unchecked_return_type = "Promise<Expression>")]
    pub fn create_sticker(
        &self,
        community: &str,
        name: &str,
        description: Option<String>,
        tag: Option<String>,
        bytes: Vec<u8>,
        mime: &str,
    ) -> js_sys::Promise {
        let tag = tag.filter(|t| !t.is_empty());
        self.create(
            community,
            ExpressionKind::Sticker,
            name,
            description,
            tag,
            &bytes,
            mime,
        )
    }

    /// Renames an expression (`MANAGE_EMOJIS`).
    #[wasm_bindgen(js_name = renameExpression, unchecked_return_type = "Promise<Expression>")]
    pub fn rename_expression(&self, community: &str, id: &str, name: &str) -> js_sys::Promise {
        self.in_community_named(
            community,
            "expression.update",
            json!({ "expression_id": id, "name": name }),
        )
    }

    /// Changes any of `{name, description, tag}` of an expression; `null` clears a sticker's
    /// description or tag (the tag from zaun-host 0.7.1).
    #[wasm_bindgen(js_name = updateExpression, unchecked_return_type = "Promise<Expression>")]
    pub fn update_expression(
        &self,
        community: &str,
        id: &str,
        changes: JsValue,
    ) -> js_sys::Promise {
        let mut body = super::convert::from_js(&changes);
        body["expression_id"] = id.into();
        self.in_community_named(community, "expression.update", body)
    }

    /// Deletes an expression (`MANAGE_EMOJIS`); messages keep its id.
    #[wasm_bindgen(js_name = deleteExpression, unchecked_return_type = "Promise<any>")]
    pub fn delete_expression(&self, community: &str, id: &str) -> js_sys::Promise {
        self.in_community_named(
            community,
            "expression.delete",
            json!({ "expression_id": id }),
        )
    }

    /// Posts up to 3 of the community's stickers, with optional text.
    #[wasm_bindgen(js_name = sendStickers, unchecked_return_type = "Promise<any>")]
    pub fn send_stickers(
        &self,
        community: &str,
        channel: &str,
        content: &str,
        stickers: Vec<String>,
    ) -> js_sys::Promise {
        let target = community_id(community).and_then(|c| {
            let ch = ChannelId::from_b64(channel)
                .map_err(|_| failure("bad_argument", "channel is not a valid id"))?;
            Ok((c, ch))
        });
        let ids = Value::from(stickers.clone());
        let target = target.and_then(|(c, ch)| self.stickers_for(c, &ids).map(|()| (c, ch)));
        match target {
            Ok((c, ch)) => super::client::named(
                &self.shared,
                c,
                Some(ch),
                "message.send",
                json!({ "content": content, "sticker_ids": stickers }),
            ),
            Err(e) => js_sys::Promise::reject(&e),
        }
    }
}

impl ZaunClient {
    /// `stickers` (`null`: none) checked against `community`'s catalogue: at most 3, none
    /// twice, each one of its stickers.
    pub(super) fn stickers_for(
        &self,
        community: CommunityId,
        stickers: &Value,
    ) -> Result<(), JsValue> {
        let ids: Vec<ExpressionId> = match stickers {
            Value::Null => return Ok(()),
            v => serde_json::from_value(v.clone())
                .map_err(|e| failure("bad_argument", format!("sticker_ids: {e}")))?,
        };
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&crate::error::Error::Closed))?;
        let data = cache
            .get(&community)
            .ok_or_else(|| error(&crate::error::Error::UnknownCommunity))?;
        data.check_stickers(&ids).map_err(|e| error(&e))
    }

    fn in_community_named(&self, community: &str, name: &str, body: Value) -> js_sys::Promise {
        match community_id(community) {
            Ok(c) => super::client::named(&self.shared, c, None, name, body),
            Err(e) => js_sys::Promise::reject(&e),
        }
    }
}
