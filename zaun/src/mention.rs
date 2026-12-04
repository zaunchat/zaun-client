//! Mentions (specification §8.5): the text that shows one and the list that notifies.

use zaun_community_protocol::ids::{MemberId, RoleId};
use zaun_community_protocol::limits::{MENTION_MEMBERS, MENTION_ROLES};

/// Who a message mentions, as the protocol has it ([`Message::mentions`](crate::Message)).
pub use zaun_community_protocol::command::object::Mentions;

/// The text that shows `@everyone`.
pub const EVERYONE: &str = "@everyone";

/// The text that shows a member mention, `<@id>` (discord.js `userMention`). It only shows
/// where the mention is: the message's mentions list is what notifies.
#[must_use]
pub fn member(id: MemberId) -> String {
    format!("<@{}>", id.to_b64())
}

/// The text that shows a role mention, `<@&id>` (discord.js `roleMention`).
#[must_use]
pub fn role(id: RoleId) -> String {
    format!("<@&{}>", id.to_b64())
}

/// The mentions `content` shows: `<@id>` (and Discord's `<@!id>`) for members, `<@&id>` for
/// roles, `@everyone`. Each id once, in order, at most 50 members and 20 roles; malformed
/// ids are skipped. Use it on text this member wrote, not on text from someone else.
#[must_use]
pub fn parse(content: &str) -> Mentions {
    let mut out = Mentions {
        everyone: content.contains(EVERYONE),
        ..Mentions::default()
    };
    let mut rest = content;
    while let Some(start) = rest.find("<@") {
        rest = &rest[start + 2..];
        // A tag ends at the first `>`; a `<` or a space first means this was not one.
        let end = rest
            .find(|c: char| c == '>' || c == '<' || c.is_whitespace())
            .unwrap_or(rest.len());
        if !rest[end..].starts_with('>') {
            continue;
        }
        let inner = &rest[..end];
        rest = &rest[end + 1..];
        if let Some(id) = inner.strip_prefix('&') {
            if let Ok(id) = RoleId::from_b64(id)
                && out.roles.len() < MENTION_ROLES
                && !out.roles.contains(&id)
            {
                out.roles.push(id);
            }
        } else if let Ok(id) = MemberId::from_b64(inner.strip_prefix('!').unwrap_or(inner))
            && out.members.len() < MENTION_MEMBERS
            && !out.members.contains(&id)
        {
            out.members.push(id);
        }
    }
    out
}

/// `extra` added to `into`: `everyone` if either has it, each member and role once.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn merge(into: &mut Mentions, extra: Mentions) {
    into.everyone |= extra.everyone;
    for m in extra.members {
        if !into.members.contains(&m) {
            into.members.push(m);
        }
    }
    for r in extra.roles {
        if !into.roles.contains(&r) {
            into.roles.push(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: MemberId = MemberId::from_bytes([1; 16]);
    const R: RoleId = RoleId::from_bytes([2; 16]);

    #[test]
    fn parse_reads_each_well_formed_mention_once() {
        // `<@ x` and `<@&` are not tags; the well-formed tags right after them still count.
        let b = MemberId::from_bytes([3; 16]);
        let text = format!(
            "<@ x {} {} <@!{}> <@&{} @everyone <@nope> <@&{}x>",
            member(b),
            member(A),
            A.to_b64(),
            role(R),
            R.to_b64()
        );
        let m = parse(&text);
        assert!(m.everyone);
        assert_eq!((m.members, m.roles), (vec![b, A], vec![R]));
        assert_eq!(parse("plain"), Mentions::default());
    }

    #[test]
    fn parse_stops_at_the_protocol_limits() {
        let many: String = (0..60u8)
            .map(|n| member(MemberId::from_bytes([n; 16])))
            .collect();
        assert_eq!(parse(&many).members.len(), MENTION_MEMBERS);
    }
}
