//! DM channel objects, snapshot pages holding DMs, DMs learnt from messages, DM commands.

use serde_json::{Value, json};
use zaun_community_protocol::command::Body;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};

use super::{DmChannel, DmOpen, SettingsUpdate, named, observe, split};
use crate::cache::CommunityData;

const ME: MemberId = MemberId::from_bytes([1; 16]);
const BOT: MemberId = MemberId::from_bytes([2; 16]);
const DM: ChannelId = ChannelId::from_bytes([3; 16]);
const GENERAL: ChannelId = ChannelId::from_bytes([4; 16]);
const C: CommunityId = CommunityId::from_bytes([5; 32]);

fn dm_object() -> Value {
    json!({
        "channel_id": DM.to_b64(), "kind": { "t": "dm" }, "name": "",
        "participants": [BOT.to_b64(), ME.to_b64()], "position": 0,
    })
}

fn text_channel() -> Value {
    json!({
        "channel_id": GENERAL.to_b64(), "kind": { "t": "text" }, "name": "general", "topic": null,
        "parent_id": null, "position": 0, "slowmode_s": 0, "locked": false,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "full" }, "history_rev": 0,
        "distribution": { "t": "direct_simplex" }, "overrides": [],
    })
}

#[test]
fn a_dm_channel_object_decodes_with_its_participants_and_keeps_the_rest() {
    let dm: DmChannel = serde_json::from_value(dm_object()).unwrap();
    assert_eq!(dm.channel_id, DM);
    assert_eq!(dm.other(ME), BOT);
    assert_eq!(dm.other(BOT), ME);
    assert!(DmChannel::is_dm_object(&dm_object()));
    assert!(!DmChannel::is_dm_object(&text_channel()));
    let back = serde_json::to_value(&dm).unwrap();
    assert_eq!(back["kind"]["t"], "dm");
}

#[test]
fn a_snapshot_page_with_a_dm_decodes_and_hands_the_dm_back() {
    let page = json!({ "as_of_member_seq": 3, "items": [text_channel(), dm_object()] });
    let (page, dms) = split(&page.to_string()).unwrap();
    assert_eq!(page.items.len(), 1, "the community channel stays");
    assert_eq!(dms.len(), 1);
    assert_eq!(dms[0].channel_id, DM);
    assert!(split("[]").is_none(), "not a page");
}

#[test]
fn a_message_outside_the_visible_channels_is_a_dm_known_once() {
    let mut c = CommunityData::new(C, ME, false);
    c.loaded = true;
    let (is_dm, new) = observe(&mut c, DM, BOT);
    assert!(is_dm);
    assert_eq!(
        new.unwrap().participants,
        DmChannel::between(DM, ME, BOT).participants
    );
    let (is_dm, new) = observe(&mut c, DM, BOT);
    assert!(is_dm && new.is_none(), "the second message finds it known");
}

#[test]
fn messages_before_the_snapshot_or_from_oneself_are_not_taken_for_dms() {
    let mut c = CommunityData::new(C, ME, false);
    assert_eq!(observe(&mut c, DM, BOT), (false, None), "not loaded yet");
    c.loaded = true;
    assert_eq!(
        observe(&mut c, DM, ME),
        (false, None),
        "own echo of an unknown channel"
    );
    assert!(c.dms.is_empty());
}

#[test]
fn the_dm_commands_go_by_their_wire_names() {
    assert_eq!(DmOpen::NAME, "dm.open");
    assert_eq!(SettingsUpdate::NAME, "member.settings.update");
    let body = json!({ "member_id": BOT.to_b64() });
    let (_, kind) = named("dm.open", &body, C, None).unwrap().unwrap();
    assert_eq!(kind, "dm.open");
    assert!(
        named("dm.open", &json!({}), C, None).unwrap().is_err(),
        "member_id is required"
    );
    assert!(
        named("message.send", &json!({}), C, None).is_none(),
        "not a DM command"
    );
    let off = serde_json::to_value(SettingsUpdate {
        dms_from_bots: Some(false),
    })
    .unwrap();
    assert_eq!(off, json!({ "dms_from_bots": false }));
}

#[test]
fn dm_answers_update_the_cache_and_say_what_changed() {
    use crate::event::Event;
    let cache = crate::driver::Shared::default();
    let mut c = CommunityData::new(C, ME, false);
    c.loaded = true;
    cache.lock().unwrap().insert(C, c);
    let open = super::settle(&cache, C, "dm.open", &json!({}), &dm_object());
    assert!(matches!(open.as_slice(), [Event::DmCreated { dm, .. }] if dm.channel_id == DM));
    let again = super::settle(&cache, C, "dm.open", &json!({}), &dm_object());
    assert!(again.is_empty(), "opening a known DM says nothing new");
    let listed = super::settle(
        &cache,
        C,
        "dm.list",
        &json!({}),
        &json!({ "channels": [dm_object()] }),
    );
    assert!(listed.is_empty());
    let close = json!({ "channel_id": DM.to_b64() });
    let closed = super::settle(&cache, C, "dm.close", &close, &json!({}));
    assert!(matches!(closed.as_slice(), [Event::DmClosed { channel, .. }] if *channel == DM));
    assert!(cache.lock().unwrap()[&C].dms.is_empty());
}
