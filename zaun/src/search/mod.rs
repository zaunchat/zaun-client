//! Discord-style message search (specification §8.5 `message.search`): a typed
//! [`SearchQuery`], a parser for the search bar's syntax ([`parse`]: `from:` `mentions:`
//! `has:` `before:` `after:` `during:` `in:` `pinned:` `authorType:` and free text) that keeps
//! where each filter sits for chips and autocomplete, and the resolution of names and days
//! into a query ([`ParsedSearch::to_query`]). [`Community::search`](crate::Community::search)
//! sends one.
//!
//! The host answers from its index; this client keeps no message history to search itself.

mod chunks;
mod date;
mod json;
mod key;
mod query;
mod resolve;
#[cfg(not(target_arch = "wasm32"))]
mod results;
mod syntax;

#[cfg(test)]
mod tests;

pub use chunks::HAS_WORDS;
pub use date::Date;
pub use json::parsed_json;
pub use key::FilterKey;
pub use query::SearchQuery;
pub use resolve::{Directory, ResolveError};
#[cfg(not(target_arch = "wasm32"))]
pub use results::{SearchHit, SearchResults};
pub use syntax::{FilterValue, Named, ParsedSearch, Token, ValueError, parse};
pub use zaun_community_protocol::command::message::search_terms::highlights;
pub use zaun_community_protocol::command::message::{AuthorType, HasKind, SearchSort};
