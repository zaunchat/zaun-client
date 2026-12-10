//! The search bar split into whitespace-separated chunks, a `"quoted run"` kept whole (also
//! after a key: `from:"Ada L"`), with where each chunk sits; and the `has:` words.

use zaun_community_protocol::command::message::HasKind;

use super::syntax::ValueError;

/// The chunks of `input` with their `[start, end)` spans in Unicode scalar values.
#[must_use]
pub fn split(input: &str) -> Vec<((usize, usize), String)> {
    let mut out = Vec::new();
    let mut current: Option<(usize, String)> = None;
    let mut quoted = false;
    for (i, c) in input.chars().enumerate() {
        if c.is_whitespace() && !quoted {
            if let Some((start, chunk)) = current.take() {
                out.push(((start, i), chunk));
            }
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        }
        current.get_or_insert_with(|| (i, String::new())).1.push(c);
    }
    if let Some((start, chunk)) = current {
        out.push(((start, input.chars().count()), chunk));
    }
    out
}

/// A `has:` word (lowercase): Zaun's kinds, their common synonyms, and kinds the syntax names
/// that Zaun has no counterpart for.
pub fn has_kind(word: &str) -> Result<HasKind, ValueError> {
    Ok(match word {
        "link" => HasKind::Link,
        "embed" => HasKind::Embed,
        "file" | "attachment" => HasKind::File,
        "image" => HasKind::Image,
        "video" => HasKind::Video,
        "sound" | "audio" => HasKind::Sound,
        "sticker" => HasKind::Sticker,
        "poll" | "forward" | "snapshot" => return Err(ValueError::Unsupported),
        _ => return Err(ValueError::Invalid),
    })
}

/// The `has:` words a search bar offers, in order.
pub const HAS_WORDS: [&str; 7] = [
    "link", "embed", "file", "image", "video", "sound", "sticker",
];
