//! Showing message text with custom emoji (specification §8.16): each `<:name:id>` becomes
//! the community's emoji when the catalogue has that id, and `:name:` text when it does
//! not (deleted, or another community's). A message of nothing but emoji is shown large.

use serde::Serialize;
use zaun_community_protocol::command::object::{Expression, ExpressionKind};
use zaun_community_protocol::expression::{Segment, segments};

use crate::cache::CommunityData;

/// A piece of text to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Piece {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// One of the community's emoji; its image is `expression.sha3_256`.
    Emoji {
        /// The emoji as the catalogue has it (its current name).
        expression: Expression,
    },
    /// An emoji the catalogue does not have: show `text` (`:name:`).
    Missing {
        /// `:name:`, the name it was written with.
        text: String,
    },
}

/// `text` as pieces for `community`.
#[must_use]
pub fn render(text: &str, community: &CommunityData) -> Vec<Piece> {
    segments(text)
        .into_iter()
        .map(|s| match s {
            Segment::Text(t) => Piece::Text { text: t.to_owned() },
            Segment::Emoji(r, _) => match community.expressions.get(&r.id) {
                Some(e) if e.kind == ExpressionKind::Emoji => Piece::Emoji {
                    expression: e.clone(),
                },
                Some(_) | None => Piece::Missing { text: r.fallback() },
            },
        })
        .collect()
}

/// The most emoji a message may hold and still be shown large (as Discord does).
pub const JUMBO_MAX: usize = 27;

/// Whether `text` is only emoji (custom ones the community has, and Unicode ones) and
/// whitespace, at most [`JUMBO_MAX`] of them: such a message is shown large.
#[must_use]
pub fn jumbo(text: &str, community: &CommunityData) -> bool {
    let mut count = 0;
    for piece in render(text, community) {
        match piece {
            Piece::Emoji { .. } => count += 1,
            Piece::Missing { .. } => return false,
            Piece::Text { text } => {
                for cluster in text.split_whitespace() {
                    if !cluster.chars().all(emoji_char) {
                        return false;
                    }
                    count += cluster.chars().filter(|c| pictographic(*c)).count();
                }
            }
        }
    }
    count > 0 && count <= JUMBO_MAX
}

/// A pictographic scalar: the Unicode emoji blocks (an approximation of
/// `Extended_Pictographic` without the tables).
fn pictographic(c: char) -> bool {
    matches!(u32::from(c),
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2190..=0x21FF
        | 0x2300..=0x23FF | 0x25A0..=0x25FF | 0x2934..=0x2935 | 0x3030 | 0x303D | 0x3297
        | 0x3299 | 0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x24C2)
}

/// A scalar that may be part of an emoji sequence: pictographs, joiners, variation
/// selectors, keycaps, tags and regional indicators (inside the first range).
fn emoji_char(c: char) -> bool {
    pictographic(c)
        || matches!(
            u32::from(c),
            0x200D | 0xFE0F | 0xFE0E | 0x20E3 | 0xE0020..=0xE007F
        )
        || c.is_ascii_digit()
        || matches!(c, '#' | '*')
}
