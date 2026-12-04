//! Who an edit notifies: the same builders as a post's, sent with `message.edit`. Naming any
//! replaces the message's mentions; naming none leaves them as they are.

use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::ids::{MemberId, RoleId};

use super::mentions::{add_member, add_role};
use super::options::EditMessage;
use crate::mention;

impl EditMessage {
    /// Notifies `member`, as [`MessageOptions::mention_member`](crate::MessageOptions::mention_member).
    /// Any mention on an edit replaces all of the message's mentions, and needs
    /// `SEND_MESSAGES`.
    #[must_use]
    pub fn mention_member(mut self, member: MemberId) -> Self {
        add_member(&mut self.mentions, member);
        self
    }

    /// Notifies the members with `role`, as
    /// [`MessageOptions::mention_role`](crate::MessageOptions::mention_role).
    #[must_use]
    pub fn mention_role(mut self, role: RoleId) -> Self {
        add_role(&mut self.mentions, role);
        self
    }

    /// Notifies everyone who can see the channel (needs `MENTION_EVERYONE`; dropped without).
    #[must_use]
    pub fn mention_everyone(mut self) -> Self {
        self.mentions.get_or_insert_with(Mentions::default).everyone = true;
        self
    }

    /// Replaces the message's mentions with exactly `mentions`; [`Mentions::default`] clears
    /// them, `@everyone` too.
    #[must_use]
    pub fn mentions(mut self, mentions: Mentions) -> Self {
        self.mentions = Some(mentions);
        self
    }

    /// Also notifies whoever the text shows (see [`mention::parse`]): the new text, or the
    /// message's own when the edit keeps it. The edit then always sends mentions, so text
    /// that shows none clears them. Only for text this member wrote.
    #[must_use]
    pub const fn mentions_from_content(mut self) -> Self {
        self.mentions_from_content = true;
        self
    }

    /// The mentions to send with `content` (the text the edit leaves the message with):
    /// `None` when the edit names none, so the message keeps its own.
    pub(crate) fn mentions_for(&self, content: &str) -> Option<Mentions> {
        if !self.mentions_from_content {
            return self.mentions.clone();
        }
        let mut out = self.mentions.clone().unwrap_or_default();
        mention::merge(&mut out, mention::parse(content));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: MemberId = MemberId::from_bytes([1; 16]);
    const B: MemberId = MemberId::from_bytes([3; 16]);
    const R: RoleId = RoleId::from_bytes([2; 16]);

    #[test]
    fn an_edit_naming_nobody_leaves_the_mentions_and_the_text_alone_never_names() {
        let text = format!("hi {}", mention::member(A));
        assert_eq!(EditMessage::from(text.as_str()).mentions_for(&text), None);
        let cleared = EditMessage::new().mentions(Mentions::default());
        assert_eq!(cleared.mentions_for(&text), Some(Mentions::default()));
    }

    #[test]
    fn an_edits_mentions_are_named_once_and_read_from_the_text_it_leaves() {
        let o = EditMessage::new()
            .mention_member(B)
            .mention_member(B)
            .mention_role(R)
            .mentions_from_content();
        // The message keeps its text: the mentions it shows are read from that.
        let kept = format!(
            "{} and {} @everyone",
            mention::member(A),
            mention::member(B)
        );
        assert_eq!(
            o.mentions_for(&kept),
            Some(Mentions {
                everyone: true,
                members: vec![B, A],
                roles: vec![R],
            })
        );
        let everyone = EditMessage::new().mention_everyone().mentions_for("x");
        assert_eq!(everyone.map(|m| m.everyone), Some(true));
        // From the text alone, with nothing named: an empty set, which clears them.
        let none = EditMessage::new()
            .mentions_from_content()
            .mentions_for("plain");
        assert_eq!(none, Some(Mentions::default()));
    }
}
