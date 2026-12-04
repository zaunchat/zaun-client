//! Who a post notifies: discord.js's `allowedMentions`, named explicitly as the protocol does.

use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::ids::{MemberId, RoleId};

use super::options::MessageOptions;
use crate::mention;

/// `member` added to `m` (made empty first when absent), once.
pub(super) fn add_member(m: &mut Option<Mentions>, member: MemberId) {
    let list = &mut m.get_or_insert_with(Mentions::default).members;
    if !list.contains(&member) {
        list.push(member);
    }
}

/// `role` added to `m` (made empty first when absent), once.
pub(super) fn add_role(m: &mut Option<Mentions>, role: RoleId) {
    let list = &mut m.get_or_insert_with(Mentions::default).roles;
    if !list.contains(&role) {
        list.push(role);
    }
}

impl MessageOptions {
    fn mentions_mut(&mut self) -> &mut Mentions {
        self.mentions.get_or_insert_with(Mentions::default)
    }

    /// Notifies `member` (write [`mention::member`] in the text to show where). Each member
    /// counts once; at most 50.
    #[must_use]
    pub fn mention_member(mut self, member: MemberId) -> Self {
        add_member(&mut self.mentions, member);
        self
    }

    /// Notifies the members with `role` ([`mention::role`] shows it). The host drops a role
    /// that is not mentionable unless this member has `MENTION_EVERYONE`. At most 20.
    #[must_use]
    pub fn mention_role(mut self, role: RoleId) -> Self {
        add_role(&mut self.mentions, role);
        self
    }

    /// Notifies everyone who can see the channel (needs `MENTION_EVERYONE`; dropped without).
    #[must_use]
    pub fn mention_everyone(mut self) -> Self {
        self.mentions_mut().everyone = true;
        self
    }

    /// Notifies exactly `mentions`.
    #[must_use]
    pub fn mentions(mut self, mentions: Mentions) -> Self {
        self.mentions = Some(mentions);
        self
    }

    /// Also notifies whoever the text shows (`<@id>`, `<@&id>`, `@everyone`; see
    /// [`mention::parse`]). Call it after [`content`](Self::content), and only for text
    /// this member wrote.
    #[must_use]
    pub fn mentions_from_content(mut self) -> Self {
        let found = mention::parse(&self.content);
        mention::merge(self.mentions_mut(), found);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_are_named_once_and_never_read_from_the_text_unasked() {
        let a = MemberId::from_bytes([1; 16]);
        let r = RoleId::from_bytes([2; 16]);
        let text = format!("hi {} @everyone", mention::member(a));
        assert_eq!(MessageOptions::from(text.as_str()).mentions, None);
        let o = MessageOptions::new()
            .content(text)
            .mention_member(a)
            .mention_member(a)
            .mention_role(r);
        assert_eq!(o.mentions.as_ref().map(|m| m.members.len()), Some(1));
        let parsed = o.mentions_from_content();
        assert_eq!(
            parsed.mentions,
            Some(Mentions {
                everyone: true,
                members: vec![a],
                roles: vec![r],
            })
        );
    }
}
