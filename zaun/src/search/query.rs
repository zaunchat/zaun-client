//! [`SearchQuery`]: a typed `message.search` (specification §8.5), built in steps.

use zaun_community_protocol::command::message::{AuthorType, HasKind, Search, SearchSort};
use zaun_community_protocol::command::{BodyError, Validate};
use zaun_community_protocol::ids::{ChannelId, MemberId};

/// A search of one community's messages. Every filter given must hold; `from`, `mentions`,
/// `has` and `in_channel` add to their lists (once each); times are exclusive bounds in ms.
///
/// ```
/// use zaun_client::search::{HasKind, SearchQuery};
/// let q = SearchQuery::new().text("release notes").has(HasKind::Link).limit(10);
/// assert_eq!(q.body().content.as_deref(), Some("release notes"));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    body: Search,
}

impl SearchQuery {
    /// An empty query (it must get text or a filter before it is sent).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The words: whole words, `"phrases"`, `prefix*`.
    #[must_use]
    pub fn text(mut self, content: impl Into<String>) -> Self {
        let content = content.into();
        self.body.content = (!content.trim().is_empty()).then_some(content);
        self
    }

    /// Written by `member`.
    #[must_use]
    pub fn from(mut self, member: MemberId) -> Self {
        push(&mut self.body.author_ids, member);
        self
    }

    /// Naming `member` in its mentions.
    #[must_use]
    pub fn mentions(mut self, member: MemberId) -> Self {
        push(&mut self.body.mentions, member);
        self
    }

    /// Carrying `kind`.
    #[must_use]
    pub fn has(mut self, kind: HasKind) -> Self {
        push(&mut self.body.has, kind);
        self
    }

    /// In `channel` (one of those given).
    #[must_use]
    pub fn in_channel(mut self, channel: ChannelId) -> Self {
        push(&mut self.body.channel_ids, channel);
        self
    }

    /// Written by a person or by a bot.
    #[must_use]
    pub fn author_type(mut self, kind: AuthorType) -> Self {
        self.body.author_type = Some(kind);
        self
    }

    /// Accepted before `ms` (exclusive); a second call keeps the earlier bound.
    #[must_use]
    pub fn before(mut self, ms: u64) -> Self {
        self.body.before = Some(self.body.before.map_or(ms, |b| b.min(ms)));
        self
    }

    /// Accepted after `ms` (exclusive); a second call keeps the later bound.
    #[must_use]
    pub fn after(mut self, ms: u64) -> Self {
        self.body.after = Some(self.body.after.map_or(ms, |a| a.max(ms)));
        self
    }

    /// Accepted in `[start_ms, end_ms)`, a day for `during:`.
    #[must_use]
    pub fn during(self, start_ms: u64, end_ms: u64) -> Self {
        self.after(start_ms.saturating_sub(1)).before(end_ms)
    }

    /// The order of hits.
    #[must_use]
    pub fn sort(mut self, sort: SearchSort) -> Self {
        self.body.sort = Some(sort);
        self
    }

    /// Hits per page, 1–25.
    #[must_use]
    pub fn limit(mut self, limit: u32) -> Self {
        self.body.limit = Some(limit);
        self
    }

    /// The page after the one whose `next` this is.
    #[must_use]
    pub fn cursor(mut self, next: impl Into<String>) -> Self {
        self.body.cursor = Some(next.into());
        self
    }

    /// The command body.
    #[must_use]
    pub const fn body(&self) -> &Search {
        &self.body
    }

    /// The host's own state-free checks (limits, an empty query), before sending.
    ///
    /// # Errors
    /// The first rule the query breaks, naming its field.
    pub fn check(&self) -> Result<(), BodyError> {
        self.body.validate()
    }
}

fn push<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}
