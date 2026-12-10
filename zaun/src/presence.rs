//! Presence (specification §10.5): who is online, idle or do-not-disturb, and doing what
//! ("Playing chess", "Listening to lofi radio"). The cache follows `presence.list` and every
//! `signal.presence`; a member missing from it is offline. Custom status text is part of the
//! member object (`member.status.set`, §8.3).

pub use zaun_community_protocol::command::object::{Activity, ActivityType};
pub use zaun_community_protocol::command::signal::PresenceStatus as Status;
use zaun_community_protocol::event::{PresenceSignal, PresenceSignals};
use zaun_community_protocol::ids::MemberId;

use crate::cache::CommunityData;

/// A member's presence as everyone else sees it (`invisible` members look `Offline`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    /// The member.
    pub member: MemberId,
    /// `Online`, `Idle`, `Dnd` or `Offline`.
    pub status: Status,
    /// What they are doing, if they said.
    pub activity: Option<Activity>,
}

impl From<&PresenceSignal> for Presence {
    fn from(p: &PresenceSignal) -> Self {
        Self {
            member: p.member_id,
            status: p.status,
            activity: p.activity.clone(),
        }
    }
}

impl Presence {
    /// How clients show the activity: "Playing chess", "Listening to lofi radio", or the
    /// custom text with its emoji.
    #[must_use]
    pub fn activity_line(&self) -> Option<String> {
        self.activity.as_ref().map(line)
    }
}

/// "Playing {name}", "Streaming {name}", "Listening to {name}", "Watching {name}",
/// "Competing in {name}", or `{emoji} {name}` for a custom one.
#[must_use]
pub fn line(a: &Activity) -> String {
    match a.kind {
        ActivityType::Playing => format!("Playing {}", a.name),
        ActivityType::Streaming => format!("Streaming {}", a.name),
        ActivityType::Listening => format!("Listening to {}", a.name),
        ActivityType::Watching => format!("Watching {}", a.name),
        ActivityType::Competing => format!("Competing in {}", a.name),
        ActivityType::Custom => match &a.emoji {
            Some(e) => format!("{e} {}", a.name),
            None => a.name.clone(),
        },
    }
}

/// An activity of `kind` named `name`, for [`Client::set_presence`](crate::Client::set_presence).
/// Set `details`, `state`, `started_at`, `url` (streaming) or `emoji` (custom) on it as needed.
#[must_use]
pub fn activity(kind: ActivityType, name: impl Into<String>) -> Activity {
    Activity {
        kind,
        name: name.into(),
        details: None,
        state: None,
        url: None,
        started_at: None,
        emoji: None,
    }
}

impl CommunityData {
    /// Applies one `signal.presence` list: an offline member leaves the presence list.
    pub(crate) fn saw_presence(&mut self, list: &PresenceSignals) {
        for p in &list.presences {
            if p.status.public() == Status::Offline {
                self.presences.remove(&p.member_id);
            } else {
                self.presences.insert(p.member_id, p.clone());
            }
        }
    }

    /// Replaces the presences with a `presence.list` answer.
    pub(crate) fn set_presences(&mut self, list: Vec<PresenceSignal>) {
        self.presences = list.into_iter().map(|p| (p.member_id, p)).collect();
    }

    /// A further `presence.list` page: its members' presences, besides those held.
    pub(crate) fn add_presences(&mut self, list: Vec<PresenceSignal>) {
        self.presences
            .extend(list.into_iter().map(|p| (p.member_id, p)));
    }

    /// `member`'s presence (offline when the cache has none).
    #[must_use]
    pub fn presence_of(&self, member: MemberId) -> Presence {
        self.presences.get(&member).map_or(
            Presence {
                member,
                status: Status::Offline,
                activity: None,
            },
            Presence::from,
        )
    }
}
