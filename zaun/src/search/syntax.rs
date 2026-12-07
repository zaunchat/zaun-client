//! Discord's search-bar syntax: `from:` `mentions:` `has:` `before:` `after:` `during:` `in:`
//! `pinned:` `authorType:` and free text, parsed into typed filters (with where each sits in
//! the input, for filter chips) and the remaining text, which the host reads as words,
//! `"phrases"` and `prefix*` (specification §8.5). Nothing is resolved here: names stay names
//! until [`super::resolve`] looks them up.

use zaun_community_protocol::command::message::{AuthorType, HasKind};
use zaun_community_protocol::ids::{ChannelId, MemberId};

use super::date::Date;

/// A filter key, matched without regard to case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterKey {
    /// `from:` a member.
    From,
    /// `mentions:` a member.
    Mentions,
    /// `has:` a kind of content.
    Has,
    /// `before:` a day.
    Before,
    /// `after:` a day.
    After,
    /// `during:` a day.
    During,
    /// `in:` a channel.
    In,
    /// `pinned:` true or false; the protocol has no pins, so it never resolves.
    Pinned,
    /// `authorType:` `user` (or `member`) or `bot`.
    AuthorType,
}

impl FilterKey {
    /// Every key, in the order a search bar offers them.
    pub const ALL: [Self; 9] = [
        Self::From,
        Self::Mentions,
        Self::Has,
        Self::Before,
        Self::After,
        Self::During,
        Self::In,
        Self::Pinned,
        Self::AuthorType,
    ];

    /// The key as written, without its colon.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::Mentions => "mentions",
            Self::Has => "has",
            Self::Before => "before",
            Self::After => "after",
            Self::During => "during",
            Self::In => "in",
            Self::Pinned => "pinned",
            Self::AuthorType => "authorType",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| {
            k.name().eq_ignore_ascii_case(text)
                || (*k == Self::AuthorType && text.eq_ignore_ascii_case("author-type"))
        })
    }
}

/// A member or channel as written: an id, or a name to look up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named<T> {
    /// An id (base64url).
    Id(T),
    /// A display or channel name, `@` / `#` and quotes removed.
    Name(String),
}

/// What a filter's value means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterValue {
    /// `from:`, `mentions:`.
    Member(Named<MemberId>),
    /// `in:`.
    Channel(Named<ChannelId>),
    /// `has:`.
    Has(HasKind),
    /// `before:`, `after:`, `during:`.
    Date(Date),
    /// `pinned:`.
    Pinned(bool),
    /// `authorType:`.
    AuthorType(AuthorType),
}

/// Why a filter's value means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueError {
    /// Nothing after the colon.
    Empty,
    /// Not a value this key takes (`has:pizza`, `before:yesterday`).
    Invalid,
    /// Valid in Discord, not in Zaun (`has:poll`, `authorType:webhook`).
    Unsupported,
}

/// One piece of the input: `span` is `[start, end)` in Unicode scalar values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// `key:value`.
    Filter {
        /// Where it is.
        span: (usize, usize),
        /// The key.
        key: FilterKey,
        /// The value as written, quotes removed.
        raw: String,
        /// What it means.
        value: Result<FilterValue, ValueError>,
    },
    /// Free text (a word, a `"phrase"`, a `prefix*`).
    Text {
        /// Where it is.
        span: (usize, usize),
        /// The text as written.
        text: String,
    },
}

/// A parsed search bar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedSearch {
    /// Every piece, in order.
    pub tokens: Vec<Token>,
    /// The free text, joined by spaces: the search's `content`.
    pub text: String,
    /// What is being typed at the end of the input, for autocomplete: a filter key and the
    /// start of its value (`from:ad` → `(Some(From), "ad")`), or the start of a word that may
    /// become a key (`fr` → `(None, "fr")`). `None` after trailing whitespace.
    pub typing: Option<(Option<FilterKey>, String)>,
}

/// Parses a search bar's text.
#[must_use]
pub fn parse(input: &str) -> ParsedSearch {
    let mut out = ParsedSearch::default();
    let chunks = super::chunks::split(input);
    for (span, chunk) in &chunks {
        let token = match chunk
            .split_once(':')
            .and_then(|(k, v)| Some((FilterKey::parse(k)?, v)))
        {
            Some((key, value)) => {
                let raw = unquote(value);
                Token::Filter {
                    span: *span,
                    key,
                    value: meaning(key, &raw),
                    raw,
                }
            }
            None => {
                if !out.text.is_empty() {
                    out.text.push(' ');
                }
                out.text.push_str(chunk);
                Token::Text {
                    span: *span,
                    text: chunk.clone(),
                }
            }
        };
        out.tokens.push(token);
    }
    let open = !input.ends_with(char::is_whitespace);
    out.typing = match out.tokens.last().filter(|_| open) {
        Some(Token::Filter { key, raw, .. }) => Some((Some(*key), raw.clone())),
        Some(Token::Text { text, .. }) if !text.starts_with('"') => Some((None, text.clone())),
        _ => None,
    };
    out
}

/// `"a b"` → `a b`; a missing closing quote is forgiven.
fn unquote(value: &str) -> String {
    value
        .strip_prefix('"')
        .map_or(value, |v| v.strip_suffix('"').unwrap_or(v))
        .to_owned()
}

fn meaning(key: FilterKey, raw: &str) -> Result<FilterValue, ValueError> {
    if raw.is_empty() {
        return Err(ValueError::Empty);
    }
    let lower = raw.to_ascii_lowercase();
    match key {
        FilterKey::From | FilterKey::Mentions => Ok(FilterValue::Member(named(raw, '@'))),
        FilterKey::In => Ok(FilterValue::Channel(named(raw, '#'))),
        FilterKey::Has => super::chunks::has_kind(&lower).map(FilterValue::Has),
        FilterKey::Before | FilterKey::After | FilterKey::During => Date::parse(raw)
            .map(FilterValue::Date)
            .ok_or(ValueError::Invalid),
        FilterKey::Pinned => match lower.as_str() {
            "true" | "yes" => Ok(FilterValue::Pinned(true)),
            "false" | "no" => Ok(FilterValue::Pinned(false)),
            _ => Err(ValueError::Invalid),
        },
        FilterKey::AuthorType => match lower.as_str() {
            "user" | "member" => Ok(FilterValue::AuthorType(AuthorType::Member)),
            "bot" => Ok(FilterValue::AuthorType(AuthorType::Bot)),
            "webhook" => Err(ValueError::Unsupported),
            _ => Err(ValueError::Invalid),
        },
    }
}

/// An id when `raw` is one, else a name without its `sigil`.
fn named<T: serde::de::DeserializeOwned>(raw: &str, sigil: char) -> Named<T> {
    serde_json::from_value(serde_json::Value::String(raw.to_owned())).map_or_else(
        |_| Named::Name(raw.trim_start_matches(sigil).to_owned()),
        Named::Id,
    )
}
