//! The filter keys of Discord's search syntax, as written and matched.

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

    pub(super) fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| {
            k.name().eq_ignore_ascii_case(text)
                || (*k == Self::AuthorType && text.eq_ignore_ascii_case("author-type"))
        })
    }
}
