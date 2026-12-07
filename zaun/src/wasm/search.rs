//! Message search in JS (specification §8.5): the search bar parser and `RawClient.search`.

use wasm_bindgen::prelude::*;

use super::client::ZaunClient;
use super::convert::{from_js, to_js};
use crate::search::{parse, parsed_json};

#[wasm_bindgen(typescript_custom_section)]
const SEARCH_TS: &str = r#"
/** One piece of a search bar's text; `start`/`end` in UTF-16 units. */
export type SearchToken =
  | { kind: "filter"; key: string; raw: string; value?: Record<string, unknown>; error?: "empty" | "invalid" | "unsupported"; start: number; end: number }
  | { kind: "text"; text: string; start: number; end: number };
/** A parsed search bar: its tokens, the free text, and what is being typed at its end. */
export type ParsedSearch = {
  tokens: SearchToken[];
  text: string;
  typing: { key: string | null; partial: string } | null;
};
"#;

/// Parses a search bar's text: `{ tokens: [{ kind: "filter", key, raw, value?, error?,
/// start, end } | { kind: "text", text, start, end }], text, typing }`, spans in UTF-16 code
/// units. Names and days are left for the caller to resolve (`community.search` does).
#[wasm_bindgen(js_name = parseSearch, unchecked_return_type = "ParsedSearch")]
#[must_use]
pub fn parse_search(input: &str) -> JsValue {
    to_js(&parsed_json(input, &parse(input)))
}

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// `message.search` in `community` with the protocol body (`content`, `author_ids`, …);
    /// resolves with the page (`hits`, `total`, `total_capped`, `next`).
    #[wasm_bindgen(js_name = searchMessages, unchecked_return_type = "Promise<any>")]
    pub fn search_messages(&self, community: &str, body: JsValue) -> js_sys::Promise {
        self.in_community(community, "message.search", from_js(&body))
    }
}
