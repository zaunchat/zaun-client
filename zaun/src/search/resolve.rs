//! A [`ParsedSearch`] made into a [`SearchQuery`]: member and channel names looked up in a
//! [`Directory`] (the community cache is one), days turned into times in the user's zone.

use zaun_community_protocol::ids::{ChannelId, MemberId};

use super::key::FilterKey;
use super::query::SearchQuery;
use super::syntax::{FilterValue, Named, ParsedSearch, Token, ValueError};
use crate::cache::CommunityData;

/// Where names are looked up.
pub trait Directory {
    /// The member whose display name is `name` (any case).
    fn member_named(&self, name: &str) -> Option<MemberId>;
    /// The channel named `name` (any case).
    fn channel_named(&self, name: &str) -> Option<ChannelId>;
}

impl Directory for CommunityData {
    fn member_named(&self, name: &str) -> Option<MemberId> {
        self.members
            .values()
            .find(|m| m.display_name.eq_ignore_ascii_case(name))
            .map(|m| m.member_id)
    }

    fn channel_named(&self, name: &str) -> Option<ChannelId> {
        self.channels
            .values()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .map(|c| c.channel_id)
    }
}

/// Why a parsed search does not make a query; `span` is the filter's place in the input.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    /// `has:pizza`, `before:yesterday`, `from:` with nothing after it.
    #[error("{key}: does not take {raw:?}")]
    Invalid {
        /// The key, as written in the syntax.
        key: &'static str,
        /// The value.
        raw: String,
        /// Where.
        span: (usize, usize),
    },
    /// Valid in the syntax, not in Zaun: `pinned:` (no pins), `has:poll`, `authorType:webhook`.
    #[error("{key}:{raw} is not supported")]
    Unsupported {
        /// The key.
        key: &'static str,
        /// The value.
        raw: String,
        /// Where.
        span: (usize, usize),
    },
    /// A prefix with fewer than 3 letters or digits before its `*` (`ab*`): it would match
    /// most words, so the host refuses it (`BAD_REQUEST{field: "content"}`).
    #[error("{raw:?}: a prefix needs 3 letters or digits before its *")]
    ShortPrefix {
        /// The text as written.
        raw: String,
        /// Where.
        span: (usize, usize),
    },
    /// No member or channel by that name in the directory.
    #[error("{key}: nothing is named {raw:?}")]
    Unknown {
        /// The key.
        key: &'static str,
        /// The name.
        raw: String,
        /// Where.
        span: (usize, usize),
    },
}

impl ParsedSearch {
    /// The query this search bar asks for, `utc_offset_minutes` east of UTC for its days:
    /// `before:D` is before D's first millisecond, `after:D` after its last, `during:D`
    /// within it.
    ///
    /// # Errors
    /// The first filter that names nothing, is malformed or is not supported, or the first
    /// prefix too short to search for.
    pub fn to_query(
        &self,
        dir: &impl Directory,
        utc_offset_minutes: i32,
    ) -> Result<SearchQuery, ResolveError> {
        let mut q = SearchQuery::new().text(self.text.clone());
        for token in &self.tokens {
            let (span, key, raw, value) = match token {
                Token::Filter {
                    span,
                    key,
                    raw,
                    value,
                } => (span, key, raw, value),
                Token::Text {
                    span,
                    text,
                    error: Some(_),
                } => {
                    return Err(ResolveError::ShortPrefix {
                        raw: text.clone(),
                        span: *span,
                    });
                }
                Token::Text { error: None, .. } => continue,
            };
            let (k, span) = (key.name(), *span);
            let err = |e: ValueError| match e {
                ValueError::Unsupported => ResolveError::Unsupported {
                    key: k,
                    raw: raw.clone(),
                    span,
                },
                ValueError::Empty | ValueError::Invalid => ResolveError::Invalid {
                    key: k,
                    raw: raw.clone(),
                    span,
                },
            };
            let unknown = || ResolveError::Unknown {
                key: k,
                raw: raw.clone(),
                span,
            };
            // `parse` gives each key only its own kind of value; the other pairs fail closed.
            use FilterKey as K;
            q = match value.clone().map_err(err)? {
                FilterValue::Member(m) => {
                    let id = match m {
                        Named::Id(id) => id,
                        Named::Name(n) => dir.member_named(&n).ok_or_else(unknown)?,
                    };
                    match key {
                        K::From => q.from(id),
                        K::Mentions => q.mentions(id),
                        K::Has
                        | K::Before
                        | K::After
                        | K::During
                        | K::In
                        | K::Pinned
                        | K::AuthorType => return Err(err(ValueError::Invalid)),
                    }
                }
                FilterValue::Channel(c) => q.in_channel(match c {
                    Named::Id(id) => id,
                    Named::Name(n) => dir.channel_named(&n).ok_or_else(unknown)?,
                }),
                FilterValue::Has(kind) => q.has(kind),
                FilterValue::AuthorType(t) => q.author_type(t),
                FilterValue::Date(d) => {
                    let (start, end) = d.span_ms(utc_offset_minutes);
                    let ms = |t: i64| u64::try_from(t).unwrap_or(0);
                    match key {
                        K::Before => q.before(ms(start)),
                        K::After => q.after(ms(end).saturating_sub(1)),
                        K::During => q.during(ms(start), ms(end)),
                        K::From | K::Mentions | K::Has | K::In | K::Pinned | K::AuthorType => {
                            return Err(err(ValueError::Invalid));
                        }
                    }
                }
                FilterValue::Pinned(_) => return Err(err(ValueError::Unsupported)),
            };
        }
        Ok(q)
    }
}
