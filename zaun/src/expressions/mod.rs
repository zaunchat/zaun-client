//! Custom emoji and stickers (specification §8.16): the catalogue in each community's cache,
//! the image cache, preparing an image for upload, assembling fetched images, and showing
//! `<:name:id>` in text.
//!
//! The catalogue is part of the snapshot every session loads (the client names the
//! revision it holds, so an unchanged catalogue costs an empty page beside the others) and
//! is kept current by `expression.*` events. Images are fetched lazily by hash, inline:
//! several small ones per answer, a large sticker in pieces. An image never changes under
//! its hash, so it is cached for good, within the cache's byte bound.

mod assemble;
mod avatar;
mod banner;
mod catalogue;
mod images;
mod prepare;
mod quota;
pub mod render;
#[cfg(test)]
mod tests;

pub use assemble::Pieces;
pub use avatar::{AvatarImage, PreparedAvatar, prepare_avatar};
pub use banner::prepare_banner;
pub use images::{IMAGE_CACHE_BYTES, ImageCache};
pub use prepare::{Prepared, prepare};
pub use quota::{ExpressionQuota, STICKERS_PER_MESSAGE};
pub use render::{Piece, jumbo, render};
pub use zaun_community_protocol::command::object::{Expression, ExpressionKind};
pub use zaun_community_protocol::expression::{EmojiRef, emoji_name_from, emoji_name_ok, find};
