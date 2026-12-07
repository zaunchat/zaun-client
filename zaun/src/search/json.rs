//! A [`ParsedSearch`] as the plain object JS gets from `parseSearch`: spans in UTF-16 code
//! units (what `String.prototype.slice` counts), values tagged, dates as `YYYY-MM-DD`.

use serde_json::{Value, json};

use super::syntax::{FilterValue, Named, ParsedSearch, Token, ValueError};

/// `{ tokens, text, typing }` for `input`, whose parse `p` is.
#[must_use]
pub fn parsed_json(input: &str, p: &ParsedSearch) -> Value {
    let utf16: Vec<usize> = std::iter::once(0)
        .chain(input.chars().scan(0, |n, c| {
            *n += c.len_utf16();
            Some(*n)
        }))
        .collect();
    let at = |i: usize| utf16.get(i).copied().unwrap_or(0);
    let tokens: Vec<Value> = p
        .tokens
        .iter()
        .map(|t| match t {
            Token::Filter {
                span,
                key,
                raw,
                value,
            } => {
                let mut o = json!({ "kind": "filter", "key": key.name(), "raw": raw,
                    "start": at(span.0), "end": at(span.1) });
                match value {
                    Ok(v) => o["value"] = value_json(v),
                    Err(e) => o["error"] = json!(error_name(*e)),
                }
                o
            }
            Token::Text { span, text, error } => {
                let mut o = json!({ "kind": "text", "text": text, "start": at(span.0),
                    "end": at(span.1) });
                if let Some(e) = error {
                    o["error"] = json!(error_name(*e));
                }
                o
            }
        })
        .collect();
    let typing = p
        .typing
        .as_ref()
        .map(|(key, partial)| json!({ "key": key.map(|k| k.name()), "partial": partial }));
    json!({ "tokens": tokens, "text": p.text, "typing": typing })
}

fn value_json(v: &FilterValue) -> Value {
    match v {
        FilterValue::Member(Named::Id(id)) => json!({ "member_id": id }),
        FilterValue::Member(Named::Name(n)) | FilterValue::Channel(Named::Name(n)) => {
            json!({ "name": n })
        }
        FilterValue::Channel(Named::Id(id)) => json!({ "channel_id": id }),
        FilterValue::Has(kind) => json!({ "has": kind }),
        FilterValue::Date(d) => {
            json!({ "date": format!("{:04}-{:02}-{:02}", d.year, d.month, d.day) })
        }
        FilterValue::Pinned(b) => json!({ "pinned": b }),
        FilterValue::AuthorType(t) => json!({ "author_type": t }),
    }
}

const fn error_name(e: ValueError) -> &'static str {
    match e {
        ValueError::Empty => "empty",
        ValueError::Invalid => "invalid",
        ValueError::Unsupported => "unsupported",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::parse;

    #[test]
    fn js_spans_count_utf16_units() {
        // "🎉" is two UTF-16 units.
        let input = "🎉 from:ada has:poll";
        let v = parsed_json(input, &parse(input));
        assert_eq!(v["tokens"][1]["start"], 3);
        assert_eq!(v["tokens"][1]["end"], 11);
        assert_eq!(v["tokens"][1]["value"], json!({ "name": "ada" }));
        assert_eq!(v["tokens"][2]["error"], "unsupported");
        assert_eq!(v["typing"], json!({ "key": "has", "partial": "poll" }));
        assert_eq!(v["text"], "🎉");
    }

    #[test]
    fn a_short_prefix_is_an_invalid_text_token() {
        let input = "ab* abc*";
        let v = parsed_json(input, &parse(input));
        assert_eq!(v["tokens"][0]["error"], "invalid");
        assert!(v["tokens"][1].get("error").is_none(), "{v}");
    }
}
