//! What a command is to the limiter: the budget the host charges it to (zaun-host's
//! `ratelimit/plan.rs`), and whether a person is waiting on it or it is background reading.

use zaun_community_protocol::envelope::RateCategory;

/// Who waits on a command: user actions go first, background reading yields to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    /// Something a person did: send, edit, delete, react, pin, upload, profile, interaction.
    User,
    /// Idempotent reading: history pages, member and presence lists, sync, expression and
    /// attachment fetches. Safe to delay, retry and spread.
    Background,
}

/// The lane of command `kind`: reading is background, everything else a user action.
pub(crate) fn lane(kind: &str) -> Lane {
    let reads = matches!(
        kind,
        "message.history"
            | "message.search"
            | "channel.pins"
            | "member.bans"
            | "attachment.download"
            | "expression.fetch"
            | "community.rotations"
    ) || kind.starts_with("sync.")
        || kind.ends_with(".list")
        || kind.ends_with(".get");
    if reads { Lane::Background } else { Lane::User }
}

/// The category budget the host charges command `kind` to, besides `commands`; `None` for one
/// that costs only `commands`.
pub(crate) fn category(kind: &str) -> Option<RateCategory> {
    use RateCategory as K;
    Some(match kind {
        "message.send" | "message.edit" | "message.delete" | "message.pin" | "message.unpin" => {
            K::Messages
        }
        "reaction.add" | "reaction.remove" => K::Reactions,
        "attachment.upload"
        | "attachment.download"
        | "attachment.keep"
        | "expression.create"
        | "expression.update"
        | "expression.delete"
        | "command.permissions.update" => K::Attachments,
        "message.history" | "channel.pins" => K::History,
        "message.search" => K::Search,
        "sync.events" | "sync.snapshot" | "sync.resume" | "expression.fetch" => K::Sync,
        "interaction.create" => K::Interactions,
        "member.status.set" | "member.update" | "member.avatar.set" | "member.profile.set" => {
            K::Profile
        }
        "member.kick"
        | "member.ban"
        | "member.unban"
        | "member.timeout"
        | "member.roles.update"
        | "member.profile.reset"
        | "message.bulk_delete"
        | "report.resolve" => K::Moderation,
        "voice.join" | "voice.leave" | "voice.update" | "voice.signal" | "voice.keys"
        | "voice.keys.request" | "voice.moderate" => K::Voice,
        "dm.open" => K::Dms,
        "report.create" => K::Reports,
        _ => return None,
    })
}

/// Whether slowmode applies to command `kind`: only a new message is paced by it.
pub(crate) fn slowed(kind: &str) -> bool {
    kind == "message.send"
}

/// What a post's mentions cost the `mentions` budget: 1 per member, 5 per role, 20 for
/// everyone.
pub(crate) fn mention_cost(m: &zaun_community_protocol::command::object::Mentions) -> u64 {
    let n = |len: usize| u64::try_from(len).unwrap_or(u64::MAX);
    n(m.members.len())
        .saturating_add(n(m.roles.len()).saturating_mul(5))
        .saturating_add(if m.everyone { 20 } else { 0 })
}
