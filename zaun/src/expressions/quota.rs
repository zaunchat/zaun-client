//! A community's expression counts and image bytes against the host's limits (specification
//! §8.16, `session.welcome.expressions`), and the stickers a post may carry.

use std::collections::BTreeMap;

use serde::Serialize;
use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::ids::ExpressionId;

use crate::cache::CommunityData;
use crate::error::{Error, Result};

/// Most stickers on one message (`message.send`'s `sticker_ids`, specification §8.5).
pub const STICKERS_PER_MESSAGE: usize = 3;

/// What a community's catalogue uses of the host's limits: emoji and stickers counted, and
/// image bytes summed once per image (the host counts an image two expressions share once).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExpressionQuota {
    /// Custom emoji now.
    pub emojis: u32,
    /// Custom emoji the host takes per community.
    pub max_emojis: u32,
    /// Stickers now.
    pub stickers: u32,
    /// Stickers the host takes per community.
    pub max_stickers: u32,
    /// Image bytes now, emoji and stickers together.
    pub bytes: u64,
    /// Image bytes the host takes per community.
    pub max_bytes: u64,
}

impl CommunityData {
    /// The catalogue against the limits of the host's last welcome; `None` before a welcome,
    /// or when the host named none (it then takes no custom emoji or stickers).
    #[must_use]
    pub fn expression_quota(&self) -> Option<ExpressionQuota> {
        let limits = self.expression_limits?;
        let count = |kind: ExpressionKind| {
            let n = self.expressions.values().filter(|e| e.kind == kind).count();
            u32::try_from(n).unwrap_or(u32::MAX)
        };
        let images: BTreeMap<&[u8], u64> = self
            .expressions
            .values()
            .map(|e| (e.sha3_256.as_slice(), e.size))
            .collect();
        Some(ExpressionQuota {
            emojis: count(ExpressionKind::Emoji),
            max_emojis: limits.max_emojis,
            stickers: count(ExpressionKind::Sticker),
            max_stickers: limits.max_stickers,
            bytes: images.values().sum(),
            max_bytes: limits.max_bytes,
        })
    }

    /// Checks the stickers of a post before it leaves: at most three, none twice, each a
    /// sticker of this community's catalogue (the host refuses anything else with
    /// `BAD_REQUEST{field:"sticker_ids"}`).
    ///
    /// # Errors
    /// [`Error::Protocol`] naming what is wrong.
    pub fn check_stickers(&self, stickers: &[ExpressionId]) -> Result<()> {
        if stickers.len() > STICKERS_PER_MESSAGE {
            return Err(Error::Protocol(format!(
                "sticker_ids: at most {STICKERS_PER_MESSAGE} stickers"
            )));
        }
        for (i, id) in stickers.iter().enumerate() {
            if stickers[..i].contains(id) {
                return Err(Error::Protocol(format!(
                    "sticker_ids: {} twice",
                    id.to_b64()
                )));
            }
            match self.expressions.get(id).map(|e| e.kind) {
                Some(ExpressionKind::Sticker) => {}
                Some(ExpressionKind::Emoji) => {
                    return Err(Error::Protocol(format!(
                        "sticker_ids: {} is an emoji, not a sticker",
                        id.to_b64()
                    )));
                }
                None => {
                    return Err(Error::Protocol(format!(
                        "sticker_ids: {} is not a sticker of this community",
                        id.to_b64()
                    )));
                }
            }
        }
        Ok(())
    }
}
