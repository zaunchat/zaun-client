//! The catalogue in a community's cache: snapshot pages and `expression.*` events.

use std::collections::BTreeMap;

use zaun_community_protocol::command::object::{Expression, ExpressionKind};
use zaun_community_protocol::command::sync::{SnapshotItem, SnapshotPage};
use zaun_community_protocol::event::{ExpressionChanged, ExpressionDeleted};

use crate::cache::CommunityData;

impl CommunityData {
    /// Takes one page of the `expressions` snapshot part; `true` when the catalogue changed.
    /// An empty last page naming the revision held means the catalogue is current; otherwise
    /// the pages make the whole catalogue, swapped in at the last one.
    pub(crate) fn expressions_page(&mut self, page: &SnapshotPage) -> bool {
        let unchanged = page.items.is_empty()
            && page.next.is_none()
            && self.expressions_next.is_none()
            && page.rev.is_some()
            && page.rev == self.expressions_rev;
        if unchanged {
            return false;
        }
        let next = self.expressions_next.get_or_insert_with(BTreeMap::new);
        for item in &page.items {
            if let SnapshotItem::Expression(e) = item {
                next.insert(e.expression_id, (**e).clone());
            }
        }
        if page.next.is_some() {
            return false;
        }
        self.expressions = self.expressions_next.take().unwrap_or_default();
        self.expressions_rev.clone_from(&page.rev);
        true
    }

    /// `expression.created` or `expression.updated`.
    pub(crate) fn expression_changed(&mut self, c: &ExpressionChanged) {
        self.expressions
            .insert(c.expression.expression_id, c.expression.clone());
        self.expressions_rev = Some(c.rev.clone());
    }

    /// `expression.deleted`.
    pub(crate) fn expression_deleted(&mut self, d: &ExpressionDeleted) {
        self.expressions.remove(&d.expression_id);
        self.expressions_rev = Some(d.rev.clone());
    }

    /// The custom emoji, by name.
    #[must_use]
    pub fn emojis(&self) -> Vec<&Expression> {
        self.of_kind(ExpressionKind::Emoji)
    }

    /// The stickers, by name.
    #[must_use]
    pub fn stickers(&self) -> Vec<&Expression> {
        self.of_kind(ExpressionKind::Sticker)
    }

    fn of_kind(&self, kind: ExpressionKind) -> Vec<&Expression> {
        let mut list: Vec<&Expression> = self
            .expressions
            .values()
            .filter(|e| e.kind == kind)
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// The custom emoji named `name`.
    #[must_use]
    pub fn emoji_named(&self, name: &str) -> Option<&Expression> {
        self.expressions
            .values()
            .find(|e| e.kind == ExpressionKind::Emoji && e.name == name)
    }

    /// Custom emoji whose names start with `prefix`, for `:name` autocomplete; by name, at
    /// most `limit`.
    #[must_use]
    pub fn emojis_starting(&self, prefix: &str, limit: usize) -> Vec<&Expression> {
        let prefix = prefix.to_ascii_lowercase();
        self.emojis()
            .into_iter()
            .filter(|e| e.name.starts_with(&prefix))
            .take(limit)
            .collect()
    }

    /// Whether the community has an image with this SHA3-256.
    #[must_use]
    pub fn has_image(&self, sha3: &[u8]) -> bool {
        self.expressions.values().any(|e| e.sha3_256 == sha3)
    }
}
