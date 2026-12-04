//! Mentions on the objects: who a message names, whether it names a member, and the text that
//! shows a member or a role.

use zaun_community_protocol::command::object::{Mentions, flags};

use crate::mention;
use crate::objects::{Member, Message, Role};

impl Message {
    /// Who it mentions, as the host honoured them: `everyone`, `members`, `roles`. For a
    /// message this client just posted, the ones it asked for.
    #[must_use]
    pub const fn mentions(&self) -> &Mentions {
        &self.mentions
    }

    /// Whether it mentions `member`: by id, by one of the member's roles (as the cache has
    /// them), or by `@everyone`.
    #[must_use]
    pub fn mentions_member(&self, member: &Member) -> bool {
        let m = &self.mentions;
        m.everyone
            || m.members.contains(&member.id())
            || (!m.roles.is_empty() && member.roles().iter().any(|r| m.roles.contains(&r.id())))
    }

    /// Whether it mentions this client's member (a client notifies its member then, unless
    /// the message is [`silent`](Self::silent)).
    #[must_use]
    pub fn mentions_me(&self) -> bool {
        self.channel
            .community
            .me()
            .is_some_and(|me| self.mentions_member(&me))
    }

    /// Sent with `SUPPRESS_NOTIFICATIONS`: its mentions notify nobody.
    #[must_use]
    pub const fn silent(&self) -> bool {
        self.flags & flags::SUPPRESS_NOTIFICATIONS != 0
    }
}

impl Member {
    /// The text that shows a mention of this member, `<@id>`.
    #[must_use]
    pub fn mention(&self) -> String {
        mention::member(self.id())
    }
}

impl Role {
    /// The text that shows a mention of this role, `<@&id>`.
    #[must_use]
    pub fn mention(&self) -> String {
        mention::role(self.id())
    }
}
