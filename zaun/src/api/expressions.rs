//! Custom emoji and stickers on a [`Community`] and its messages (specification §8.16):
//! the catalogue, creating, renaming and deleting (`MANAGE_EMOJIS`), images by hash from the
//! cache or the host, and the stickers on a message.

use zaun_community_protocol::command::expression;
use zaun_community_protocol::command::object::{Empty, Expression, ExpressionKind};
use zaun_community_protocol::ids::ExpressionId;
use zaun_community_protocol::json::Patch;

use crate::error::Result;
use crate::expressions::{Piece, prepare, render};
use crate::objects::{Community, Message};

impl Community {
    /// The custom emoji and stickers, by id.
    #[must_use]
    pub fn expressions(&self) -> Vec<Expression> {
        self.read(|c| c.expressions.values().cloned().collect())
            .unwrap_or_default()
    }

    /// One expression, if the catalogue has it.
    #[must_use]
    pub fn expression(&self, id: ExpressionId) -> Option<Expression> {
        self.read(|c| c.expressions.get(&id).cloned()).flatten()
    }

    /// The catalogue against the host's limits: counts of emoji and stickers and their image
    /// bytes, beside the most the host takes (`session.welcome.expressions`). `None` before
    /// the host's welcome, or when it keeps no custom emoji or stickers.
    #[must_use]
    pub fn expression_quota(&self) -> Option<crate::expressions::ExpressionQuota> {
        self.read(crate::cache::CommunityData::expression_quota)
            .flatten()
    }

    /// `text` as plain text, the community's emoji and `:name:` for the ones it does not have.
    #[must_use]
    pub fn render(&self, text: &str) -> Vec<Piece> {
        self.read(|c| render(text, c)).unwrap_or_default()
    }

    /// Creates a custom emoji from `bytes` (PNG, GIF or WebP, at most 128×128 and 64 KiB);
    /// metadata is stripped first. Needs `MANAGE_EMOJIS`.
    ///
    /// # Errors
    /// [`crate::Error::Image`] before anything is sent; the host's refusal (`FORBIDDEN`,
    /// `CONFLICT{name_taken | limit_reached}`, …).
    pub fn create_emoji(&self, name: &str, bytes: &[u8], mime: &str) -> Result<Expression> {
        let image = prepare(ExpressionKind::Emoji, bytes, mime)?;
        let create = expression::Create {
            kind: ExpressionKind::Emoji,
            name: name.to_owned(),
            sha3_256: image.sha3_256.to_vec(),
            mime: image.mime.to_owned(),
            description: None,
            tag: None,
        };
        self.client.create_expression(self.id, &image, create)
    }

    /// Creates a sticker from `bytes` (PNG or APNG, GIF or WebP, at most 320×320 and
    /// 512 KiB), with its related Unicode emoji `tag` if any (optional from zaun-host 0.7.1;
    /// an older host refuses a sticker without one). Needs `MANAGE_EMOJIS`.
    ///
    /// # Errors
    /// As [`create_emoji`](Self::create_emoji).
    pub fn create_sticker(
        &self,
        name: &str,
        description: Option<&str>,
        tag: Option<&str>,
        bytes: &[u8],
        mime: &str,
    ) -> Result<Expression> {
        let image = prepare(ExpressionKind::Sticker, bytes, mime)?;
        let create = expression::Create {
            kind: ExpressionKind::Sticker,
            name: name.to_owned(),
            sha3_256: image.sha3_256.to_vec(),
            mime: image.mime.to_owned(),
            description: description.map(str::to_owned),
            tag: tag.map(str::to_owned),
        };
        self.client.create_expression(self.id, &image, create)
    }

    /// Renames an expression. Needs `MANAGE_EMOJIS`.
    ///
    /// # Errors
    /// The host's refusal (`CONFLICT{name_taken}`, `BAD_REQUEST{name}`, …).
    pub fn rename_expression(&self, id: ExpressionId, name: &str) -> Result<Expression> {
        self.update_expression(id, Patch::Set(name.to_owned()), Patch::Keep, Patch::Keep)
    }

    /// Changes an expression's name, or a sticker's description or tag (`Patch::Clear`
    /// removes either; clearing the tag needs zaun-host 0.7.1). Needs `MANAGE_EMOJIS`.
    ///
    /// # Errors
    /// The host's refusal.
    pub fn update_expression(
        &self,
        id: ExpressionId,
        name: Patch<String>,
        description: Patch<String>,
        tag: Patch<String>,
    ) -> Result<Expression> {
        let body = expression::Update {
            expression_id: id,
            name,
            description,
            tag,
        };
        self.client.command(self.id, None, body)
    }

    /// Deletes an expression; messages showing it keep its id. Needs `MANAGE_EMOJIS`.
    ///
    /// # Errors
    /// The host's refusal.
    pub fn delete_expression(&self, id: ExpressionId) -> Result<()> {
        let _: Empty =
            self.client
                .command(self.id, None, expression::Delete { expression_id: id })?;
        Ok(())
    }
}

impl Message {
    /// The stickers on this message, in order.
    #[must_use]
    pub fn sticker_ids(&self) -> &[ExpressionId] {
        &self.stickers
    }

    /// Each sticker as the catalogue has it; `None` for a deleted one (show a placeholder).
    #[must_use]
    pub fn stickers(&self) -> Vec<Option<Expression>> {
        let community = &self.channel.community;
        self.stickers
            .iter()
            .map(|id| community.expression(*id))
            .collect()
    }
}
