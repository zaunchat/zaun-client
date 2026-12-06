//! Presence in the cache: `presence.list` replaces, `signal.presence` updates, offline leaves.
#![allow(clippy::unwrap_used)]

use zaun_community_protocol::command::object::ActivityType;
use zaun_community_protocol::command::signal::PresenceStatus;
use zaun_community_protocol::event::{PresenceSignal, PresenceSignals};
use zaun_community_protocol::ids::{CommunityId, MemberId};

use crate::cache::CommunityData;
use crate::presence::{activity, line};

fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

fn signal(m: MemberId, status: PresenceStatus, a: Option<ActivityType>) -> PresenceSignal {
    PresenceSignal {
        member_id: m,
        status,
        activity: a.map(|k| activity(k, "lofi radio")),
    }
}

fn one(p: PresenceSignal) -> PresenceSignals {
    PresenceSignals { presences: vec![p] }
}

#[test]
fn a_signal_list_applies_every_member_in_it() {
    let mut c = CommunityData::new(CommunityId::from_bytes([1; 32]), member(9), false);
    c.set_presences(vec![signal(member(1), PresenceStatus::Online, None)]);
    c.saw_presence(&PresenceSignals {
        presences: vec![
            signal(member(1), PresenceStatus::Offline, None),
            signal(member(2), PresenceStatus::Dnd, None),
            signal(member(3), PresenceStatus::Idle, Some(ActivityType::Playing)),
        ],
    });
    assert_eq!(c.presence_of(member(1)).status, PresenceStatus::Offline);
    assert_eq!(c.presence_of(member(2)).status, PresenceStatus::Dnd);
    assert_eq!(c.presence_of(member(3)).status, PresenceStatus::Idle);
    assert_eq!(c.presences.len(), 2);
}

#[test]
fn presences_follow_list_and_signals() {
    let mut c = CommunityData::new(CommunityId::from_bytes([1; 32]), member(9), false);
    c.set_presences(vec![
        signal(member(1), PresenceStatus::Online, None),
        signal(member(2), PresenceStatus::Dnd, Some(ActivityType::Playing)),
    ]);
    assert_eq!(c.presences.len(), 2);
    c.saw_presence(&one(signal(
        member(1),
        PresenceStatus::Idle,
        Some(ActivityType::Listening),
    )));
    let p = c.presence_of(member(1));
    assert_eq!(p.status, PresenceStatus::Idle);
    assert_eq!(p.activity_line().unwrap(), "Listening to lofi radio");
    c.saw_presence(&one(signal(member(2), PresenceStatus::Offline, None)));
    assert!(!c.presences.contains_key(&member(2)));
    assert_eq!(c.presence_of(member(2)).status, PresenceStatus::Offline);
    assert_eq!(
        c.presence_of(member(7)).status,
        PresenceStatus::Offline,
        "unknown is offline"
    );
}

#[test]
fn activity_lines() {
    assert_eq!(
        line(&activity(ActivityType::Playing, "chess")),
        "Playing chess"
    );
    assert_eq!(
        line(&activity(ActivityType::Watching, "a film")),
        "Watching a film"
    );
    assert_eq!(
        line(&activity(ActivityType::Competing, "the cup")),
        "Competing in the cup"
    );
    let mut custom = activity(ActivityType::Custom, "Taking requests");
    assert_eq!(line(&custom), "Taking requests");
    custom.emoji = Some("🎵".into());
    assert_eq!(line(&custom), "🎵 Taking requests");
}
