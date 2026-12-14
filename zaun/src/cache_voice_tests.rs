//! A voice channel's roster survives channel objects that do not carry it.

use serde_json::{Value, json};
use zaun_community_protocol::command::object::Channel;
use zaun_community_protocol::command::sync::SnapshotItem;
use zaun_community_protocol::event::{Event, Parsed};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, VoiceSessionId};

use crate::cache::CommunityData;

const LOUNGE: ChannelId = ChannelId::from_bytes([7; 16]);
const ANN: MemberId = MemberId::from_bytes([1; 16]);
const BO: MemberId = MemberId::from_bytes([2; 16]);
const CY: MemberId = MemberId::from_bytes([3; 16]);

fn session(m: MemberId) -> VoiceSessionId {
    VoiceSessionId::from_bytes(*m.as_bytes())
}

fn participant(m: MemberId) -> Value {
    json!({
        "member_id": m.to_b64(), "voice_session": session(m).to_b64(), "self_mute": false,
        "self_deaf": false, "server_mute": false, "server_deaf": false, "can_speak": true,
    })
}

/// The lounge as the host sends it: `voice` (with `head_seq`) only in a snapshot.
fn lounge(name: &str, voice: Option<&[MemberId]>) -> Value {
    let mut c = json!({
        "channel_id": LOUNGE.to_b64(), "kind": { "t": "voice" }, "name": name, "topic": null,
        "parent_id": null, "position": 0, "slowmode_s": 0, "locked": false,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "since_joined" }, "history_rev": 0,
        "distribution": { "t": "direct_simplex" }, "overrides": [],
    });
    if let Some(people) = voice {
        c["head_seq"] = json!(42);
        c["voice_participants"] = people.iter().map(|m| participant(*m)).collect();
    }
    c
}

fn event(kind: &str, body: Value) -> Event {
    match Event::parse(kind, &body.to_string()).unwrap() {
        Parsed::Known(e) => e,
        Parsed::Unknown => panic!("{kind} is not in the catalogue"),
    }
}

fn snapshot(c: &mut CommunityData, people: &[MemberId]) {
    let channel: Channel = serde_json::from_value(lounge("lounge", Some(people))).unwrap();
    c.absorb(SnapshotItem::Channel(Box::new(channel)));
}

fn roster(c: &CommunityData) -> Vec<MemberId> {
    let list = c.channels[&LOUNGE]
        .voice_participants
        .as_deref()
        .unwrap_or(&[]);
    list.iter().map(|p| p.member_id).collect()
}

#[test]
fn an_edited_voice_channel_keeps_who_is_in_it_and_its_head_seq() {
    let mut c = CommunityData::new(CommunityId::from_bytes([9; 32]), ANN, false);
    snapshot(&mut c, &[ANN, BO]);
    c.apply(&event("channel.updated", lounge("renamed", None)));
    assert_eq!(c.channels[&LOUNGE].name, "renamed");
    assert_eq!(roster(&c), vec![ANN, BO]);
    assert_eq!(c.channels[&LOUNGE].head_seq, Some(42));
    // A channel seen again (`access_gained`) keeps them too.
    c.apply(&event("channel.created", lounge("lounge", None)));
    assert_eq!(roster(&c), vec![ANN, BO]);
}

#[test]
fn joins_and_leaves_after_an_edit_change_the_kept_roster() {
    let mut c = CommunityData::new(CommunityId::from_bytes([9; 32]), ANN, false);
    snapshot(&mut c, &[ANN, BO]);
    c.apply(&event("channel.updated", lounge("renamed", None)));
    let joined = json!({ "channel_id": LOUNGE.to_b64(), "participant": participant(CY) });
    c.apply(&event("voice.joined", joined));
    assert_eq!(roster(&c), vec![ANN, BO, CY], "a join adds to the roster");
    let left = json!({
        "channel_id": LOUNGE.to_b64(), "member_id": BO.to_b64(),
        "voice_session": session(BO).to_b64(), "reason": "left",
    });
    c.apply(&event("voice.left", left));
    assert_eq!(roster(&c), vec![ANN, CY], "a leave takes one out");
}

#[test]
fn a_snapshot_still_replaces_the_roster() {
    let mut c = CommunityData::new(CommunityId::from_bytes([9; 32]), ANN, false);
    snapshot(&mut c, &[ANN, BO]);
    snapshot(&mut c, &[]);
    assert_eq!(c.channels[&LOUNGE].voice_participants, Some(Vec::new()));
}
