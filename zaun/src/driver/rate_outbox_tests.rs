//! Rate limits and posts: slowmode paces new messages in its channel (not the owner's), and
//! an outbox post the host refused for now shows its hold until it passes, keeping its
//! request so the resend is never a second post.

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::client::Prepared;
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::{Channel, Mentions, Role};
use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::ids::{ChannelId, MemberId, RoleId};

use super::rate_tests::{Log, ask, holds_told, limited, refuse, sent};
use super::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
use super::run::Driver;
use super::state::{PendingPost, Request, Waiter};
use crate::outbox::OutboxState;
use crate::rate::RateReason;

const GENERAL: ChannelId = ChannelId::from_bytes([1; 16]);
const RANDOM: ChannelId = ChannelId::from_bytes([2; 16]);

/// `GENERAL` and `RANDOM` with `slowmode_s`, and this member under an `@everyone` that may
/// post (and not bypass slowmode).
fn slow_channels(d: &Driver, slowmode_s: u32) {
    let mut cache = d.cache.lock().unwrap();
    let data = cache.get_mut(&COMMUNITY).unwrap();
    for id in [GENERAL, RANDOM] {
        let c: Channel = serde_json::from_value(serde_json::json!({
            "channel_id": id.to_b64(), "kind": { "t": "text" }, "name": "c", "topic": null,
            "parent_id": null, "position": 0, "slowmode_s": slowmode_s, "locked": false,
            "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
            "history": { "t": "since_joined" }, "history_rev": 0,
            "distribution": { "t": "direct_simplex" }, "overrides": [],
        }))
        .unwrap();
        data.channels.insert(id, c);
    }
    let bits = (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES).bits();
    let everyone: Role = serde_json::from_value(serde_json::json!({
        "role_id": RoleId::EVERYONE.to_b64(), "name": "@everyone", "color": null,
        "hoist": false, "mentionable": false, "position": 0, "permissions": bits.to_string(),
    }))
    .unwrap();
    data.roles.insert(RoleId::EVERYONE, everyone);
    let me = serde_json::from_value(serde_json::json!({
        "member_id": data.me.to_b64(), "display_name": "me", "role_ids": [], "joined_at": 0,
    }))
    .unwrap();
    data.members.insert(data.me, me);
}

#[test]
fn slowmode_paces_new_messages_in_its_channel_unless_the_member_bypasses_it() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    slow_channels(&d, 10);
    let (log, now) = (Log::default(), d.now());
    d.rate.posted(COMMUNITY, GENERAL, now);
    ask(&mut d, &log, "message.send", Some(GENERAL), "slow");
    ask(&mut d, &log, "message.edit", Some(GENERAL), "edit");
    ask(&mut d, &log, "message.send", Some(RANDOM), "elsewhere");
    assert_eq!(
        sent(&log),
        ["edit", "elsewhere"],
        "only new messages in that channel wait"
    );
    let (on, _) = holds_told(&events);
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].reason, Some(RateReason::Slowmode));
    assert_eq!(
        (on[0].scope, on[0].channel),
        (RateScope::Channel, Some(GENERAL))
    );
    assert!(on[0].until >= now + 10_000);
    d.rate_tick(now + 10_300);
    assert_eq!(sent(&log), ["edit", "elsewhere", "slow"]);

    // The owner is never slowed.
    d.cache
        .lock()
        .unwrap()
        .get_mut(&COMMUNITY)
        .unwrap()
        .is_owner = true;
    d.rate.posted(COMMUNITY, RANDOM, now + 10_300);
    ask(&mut d, &log, "message.send", Some(RANDOM), "owner");
    assert_eq!(sent(&log).last(), Some(&"owner"));
    client.close();
}

fn state(d: &Driver) -> OutboxState {
    d.outbox_view.lock().unwrap()[0].state.clone()
}

#[test]
fn a_refused_post_shows_its_hold_until_it_passes_and_keeps_its_request() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let body = message::Send {
        components: Vec::new(),
        flags: None,
        content: "hello".into(),
        reply_to: None,
        mentions: None,
        attachments: vec![],
        embeds: Vec::new(),
        sticker_ids: Vec::new(),
        sealed: None,
    };
    let prepared = Prepared::new(&body, Some(COMMUNITY), Some(GENERAL)).unwrap();
    d.on_request(Request::Post {
        prepared: Box::new(prepared.clone()),
        post: PendingPost {
            pending: 7,
            channel: GENERAL,
            author: MemberId::from_bytes([9; 16]),
            content: "hello".into(),
            embeds: Vec::new(),
            reply_to: None,
            mentions: Mentions::default(),
            stickers: Vec::new(),
        },
        created: 1_000,
    });
    let id = prepared.request_id;
    d.links
        .get_mut(&STALE)
        .unwrap()
        .waiters
        .insert(id, Waiter::Outbox(7));
    let now = d.now();
    let error = limited("member", "messages", None, 3_000);
    refuse(&mut d, id, "message.send", error, now + 3_000);

    let OutboxState::Sending {
        hold: Some(hold),
        retry_at: Some(_),
        ..
    } = state(&d)
    else {
        panic!("the post shows its hold: {:?}", state(&d));
    };
    assert_eq!(
        (hold.pending, hold.category),
        (Some(7), Some(RateCategory::Messages))
    );
    let (on, _) = holds_told(&events);
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].pending, Some(7));

    d.rate_tick(now + 3_100);
    assert!(matches!(state(&d), OutboxState::Sending { hold: None, .. }));
    let (_, off) = holds_told(&events);
    assert_eq!(off.len(), 1);
    let kept = d.outbox.items[0].prepared().unwrap();
    assert_eq!(
        kept.request_id, id,
        "the resend is the same request, never a new post"
    );
    client.close();
}
