//! Custom emoji in text for JS (specification §8.16): rendering `<:name:id>` with the
//! community's catalogue, the large-emoji rule, and `:name` autocomplete.

use wasm_bindgen::prelude::*;
use zaun_community_protocol::ids::CommunityId;

use super::client::ZaunClient;
use super::convert::{error, failure, plain};
use crate::error::Error;
use crate::expressions::{jumbo, render};

#[wasm_bindgen(typescript_custom_section)]
const EXPRESSIONS_TS: &str = r#"
/** A community's custom emoji or sticker (specification §8.16). */
export interface Expression {
  expression_id: string;
  kind: { t: "emoji" | "sticker" };
  name: string;
  animated: boolean;
  mime: "image/png" | "image/gif" | "image/webp";
  /** SHA3-256 of the image, base64url: `expressionBytes` takes it. */
  sha3_256: string;
  size: number;
  width: number;
  height: number;
  /** stickers only */
  description?: string;
  /** stickers only: a related Unicode emoji */
  tag?: string;
  created_at: number;
}
/** A piece of rendered message text. */
export type TextPiece =
  | { t: "text"; text: string }
  | { t: "emoji"; expression: Expression }
  | { t: "missing"; text: string };
/** A community's custom emoji and stickers against its host's limits (`expressionQuota`):
 * the counts and image bytes now (an image two expressions share counts once) beside the
 * most the host takes. */
export interface ExpressionQuota {
  emojis: number;
  max_emojis: number;
  stickers: number;
  max_stickers: number;
  bytes: number;
  max_bytes: number;
}
/** An image checked and stripped of metadata, ready for `createEmoji` / `createSticker`. */
export interface PreparedImage {
  bytes: Uint8Array; mime: string; sha3_256: string; width: number; height: number;
  animated: boolean;
}
"#;

fn community_id(text: &str) -> Result<CommunityId, JsValue> {
    CommunityId::from_b64(text).map_err(|_| failure("bad_argument", "community is not a valid id"))
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// `text` as pieces: plain text, the community's emoji, and `:name:` for an emoji it does
    /// not have (deleted, or another community's).
    #[wasm_bindgen(js_name = renderText, unchecked_return_type = "TextPiece[]")]
    pub fn render_text(&self, community: &str, text: &str) -> Result<JsValue, JsValue> {
        let c = community_id(community)?;
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&Error::Closed))?;
        let data = cache
            .get(&c)
            .ok_or_else(|| error(&Error::UnknownCommunity))?;
        Ok(plain(&render(text, data)))
    }

    /// The catalogue against the host's limits (from its welcome), or `null` before the
    /// welcome or when the host keeps no custom emoji or stickers.
    #[wasm_bindgen(js_name = expressionQuota, unchecked_return_type = "ExpressionQuota | null")]
    pub fn expression_quota(&self, community: &str) -> Result<JsValue, JsValue> {
        let c = community_id(community)?;
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&Error::Closed))?;
        let data = cache
            .get(&c)
            .ok_or_else(|| error(&Error::UnknownCommunity))?;
        Ok(data.expression_quota().map_or(JsValue::NULL, |q| plain(&q)))
    }

    /// Whether `text` is only emoji and whitespace (27 at most): show it large.
    #[wasm_bindgen(js_name = isJumbo)]
    pub fn is_jumbo(&self, community: &str, text: &str) -> Result<bool, JsValue> {
        let c = community_id(community)?;
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&Error::Closed))?;
        Ok(cache.get(&c).is_some_and(|d| jumbo(text, d)))
    }

    /// The custom emoji whose names start with `prefix` (`:par` → `party`), by name.
    #[wasm_bindgen(js_name = emojiAutocomplete, unchecked_return_type = "Expression[]")]
    pub fn emoji_autocomplete(
        &self,
        community: &str,
        prefix: &str,
        limit: u32,
    ) -> Result<JsValue, JsValue> {
        let c = community_id(community)?;
        let cache = self
            .shared
            .cache
            .lock()
            .map_err(|_| error(&Error::Closed))?;
        let found = cache.get(&c).map(|d| {
            d.emojis_starting(prefix, limit as usize)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>()
        });
        Ok(plain(&found.unwrap_or_default()))
    }
}
