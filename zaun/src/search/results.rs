//! A page of search hits as objects that act for themselves ([`Message`]s that reply, react
//! and delete), with the total and the next page.

use std::ops::Range;

use zaun_community_protocol::command::message::{self, SearchPage};
use zaun_community_protocol::command::object;

use super::query::SearchQuery;
use super::syntax::parse;
use crate::error::{Error, Result};
use crate::objects::{Community, Message};

/// One match.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// The message; [`Message::channel`] is where it was found.
    pub message: Message,
    /// The readable message just before it in its channel, when the host had room for it.
    pub before: Option<Message>,
    /// The readable message just after it.
    pub after: Option<Message>,
    /// Where the words matched in [`Message::content`], in Unicode scalar values (`chars()`
    /// positions).
    pub highlights: Vec<Range<usize>>,
}

/// A page of a search.
#[derive(Debug, Clone)]
pub struct SearchResults {
    community: Community,
    query: SearchQuery,
    /// The page, in the query's order.
    pub hits: Vec<SearchHit>,
    /// Matches in all, exact up to 1 000.
    pub total: u32,
    /// More than `total` match ("1000+").
    pub total_capped: bool,
    next: Option<String>,
}

impl SearchResults {
    /// Whether another page follows.
    #[must_use]
    pub const fn has_more(&self) -> bool {
        self.next.is_some()
    }

    /// The total as a person reads it: `"42"`, or `"1000+"` past the host's count.
    #[must_use]
    pub fn total_label(&self) -> String {
        format!("{}{}", self.total, if self.total_capped { "+" } else { "" })
    }

    /// The next page; `None` after the last.
    ///
    /// # Errors
    /// As [`Community::search`].
    pub fn next_page(&self) -> Result<Option<Self>> {
        let Some(next) = &self.next else {
            return Ok(None);
        };
        self.community
            .search(&self.query.clone().cursor(next.clone()))
            .map(Some)
    }
}

impl Community {
    /// Searches this community's messages that this member may read now (specification §8.5).
    ///
    /// # Errors
    /// [`Error::Protocol`] for a query the host would refuse unread (no text and no filter,
    /// too many filters); the host's refusal (`RATE_LIMITED{category:"search"}`,
    /// `QUERY_TIMEOUT` for a search too heavy for its time budget, `NOT_FOUND` for a channel
    /// this member cannot see, `FORBIDDEN{reason:"lockdown"}`); a timeout.
    pub fn search(&self, query: &SearchQuery) -> Result<SearchResults> {
        query
            .check()
            .map_err(|e| Error::Protocol(format!("message.search: {e:?}")))?;
        let page: SearchPage = self.client.command(self.id, None, query.body().clone())?;
        Ok(self.results(query.clone(), page))
    }

    /// Searches with a search bar's text (`from:ada has:link release notes`), resolving names
    /// against this client's cache and days `utc_offset_minutes` east of UTC.
    ///
    /// # Errors
    /// [`Error::Search`] for a filter that names no one or is malformed or unsupported; as
    /// [`Community::search`].
    pub fn search_text(&self, input: &str, utc_offset_minutes: i32) -> Result<SearchResults> {
        let parsed = parse(input);
        let query = match self.data() {
            Some(data) => parsed.to_query(&data, utc_offset_minutes)?,
            None => return Err(Error::UnknownCommunity),
        };
        self.search(&query)
    }

    fn results(&self, query: SearchQuery, page: SearchPage) -> SearchResults {
        let message = |m: object::Message| wrap(self, m);
        let hits = page
            .hits
            .into_iter()
            .map(|h: message::SearchHit| SearchHit {
                highlights: h
                    .highlights
                    .iter()
                    .map(|[s, e]| (*s as usize)..(*e as usize))
                    .collect(),
                before: h.before.map(message),
                after: h.after.map(message),
                message: message(h.message),
            })
            .collect();
        SearchResults {
            community: self.clone(),
            query,
            hits,
            total: page.total,
            total_capped: page.total_capped,
            next: page.next,
        }
    }
}

/// A message of the host's answer as an object of this community.
fn wrap(community: &Community, m: object::Message) -> Message {
    Message {
        channel: community.channel(m.channel_id),
        id: m.message_id,
        sequence: m.sequence,
        author: m.author_id,
        content: m.content,
        embeds: m.embeds,
        components: m.components,
        flags: m.flags,
        interaction: m.interaction_metadata.map(|b| *b),
        reply_to: m.reply_to,
        mentions: m.mentions,
        attachments: m.attachments,
        stickers: m.sticker_ids,
        kind: m.kind,
        reference: m.reference,
        pinned: m.pinned,
        timestamp: m.created_at,
    }
}
