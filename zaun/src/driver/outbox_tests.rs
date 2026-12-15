//! The outbox: a post is stored before it leaves, waits while its community is not connected,
//! survives a restart, is settled once by its answer, and a failed one is retried as a new post
//! or discarded.

use zaun_community_protocol::client::{ClientEvent, Prepared, Response};
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::Mentions;
use zaun_community_protocol::envelope::ErrorBody;
use zaun_community_protocol::ids::{ChannelId, MemberId};

use super::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
use super::run::Driver;
use super::state::{PendingPost, Request, Waiter};
use crate::event::Event;
use crate::outbox::OutboxState;

const CHANNEL: ChannelId = ChannelId::from_bytes([1; 16]);

fn post(d: &mut Driver, pending: u64) -> Prepared {
    let body = message::Send {
        components: Vec::new(),
        flags: None,
        content: format!("post {pending}"),
        reply_to: None,
        mentions: None,
        attachments: vec![],
        embeds: Vec::new(),
        sticker_ids: Vec::new(),
        sealed: None,
    };
    let prepared = Prepared::new(&body, Some(COMMUNITY), Some(CHANNEL)).unwrap();
    d.on_request(Request::Post {
        prepared: Box::new(prepared.clone()),
        post: PendingPost {
            pending,
            channel: CHANNEL,
            author: MemberId::from_bytes([9; 16]),
            content: format!("post {pending}"),
            embeds: Vec::new(),
            reply_to: None,
            mentions: Mentions::default(),
            stickers: Vec::new(),
        },
        created: 1_000,
    });
    prepared
}

fn states(d: &Driver) -> Vec<(u64, OutboxState)> {
    let view = d.outbox_view.lock().unwrap();
    view.iter().map(|e| (e.pending, e.state.clone())).collect()
}

const SENDING: OutboxState = OutboxState::Sending {
    retry_at: None,
    error: None,
    hold: None,
};

#[test]
fn a_post_while_not_connected_is_stored_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    post(&mut d, 7);
    assert!(
        events
            .try_iter()
            .all(|e| !matches!(e, Event::SendFailed { .. })),
        "not failed while away"
    );
    assert_eq!(states(&d), [(7, SENDING)]);
    drop(d);
    // The app restarts: the post is back, still on its way.
    let (mut again, _) = driver(&client, &store);
    again.restore();
    assert_eq!(states(&again), [(7, SENDING)]);
}

#[test]
fn the_answer_settles_a_post_once_and_it_leaves_the_outbox() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let p = post(&mut d, 8);
    let link = d.links.get_mut(&STALE).unwrap();
    link.waiters.insert(p.request_id, Waiter::Outbox(8));
    let ok = serde_json::json!({ "message_id": "AQEBAQEBAQEBAQEBAQEBAQ", "sequence": 4, "timestamp": 5 });
    let answer = || Response {
        request_id: p.request_id,
        kind: "message.send",
        result: Ok(serde_json::value::to_raw_value(&ok).unwrap()),
    };
    d.on_session(STALE, ClientEvent::Response(answer()));
    d.on_session(STALE, ClientEvent::Response(answer()));
    let sent: Vec<u64> = events
        .try_iter()
        .filter_map(|e| match e {
            Event::Sent { pending, message } => Some(pending + message.sequence * 1000),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [4_008], "reported once, with the host's sequence");
    assert!(states(&d).is_empty());
    let (mut again, _) = driver(&client, &store);
    again.restore();
    assert!(states(&again).is_empty(), "not sent again after a restart");
}

#[test]
fn a_refused_post_stays_failed_until_retried_as_new_or_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let p = post(&mut d, 9);
    d.links
        .get_mut(&STALE)
        .unwrap()
        .waiters
        .insert(p.request_id, Waiter::Outbox(9));
    let refusal = Response {
        request_id: p.request_id,
        kind: "message.send",
        result: Err(ErrorBody::forbidden(None, None)),
    };
    d.on_session(STALE, ClientEvent::Response(refusal));
    assert!(
        events
            .try_iter()
            .any(|e| matches!(e, Event::SendFailed { pending: 9, .. }))
    );
    assert!(matches!(states(&d)[..], [(9, OutboxState::Failed { .. })]));
    assert!(d.outbox_discard(10).is_err(), "no such post");
    d.outbox_retry(9).unwrap();
    assert_eq!(states(&d), [(9, SENDING)]);
    let renewed = d.outbox.items[0].prepared().unwrap();
    assert_ne!(renewed.request_id, p.request_id, "a retry is a new post");
    assert!(
        d.outbox_discard(9).is_err(),
        "on its way again: not discarded"
    );
}

#[test]
fn a_post_unanswered_for_a_day_fails() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let p = post(&mut d, 11);
    d.links
        .get_mut(&STALE)
        .unwrap()
        .waiters
        .insert(p.request_id, Waiter::Outbox(11));
    d.on_session(
        STALE,
        ClientEvent::GaveUp {
            request_id: p.request_id,
            kind: "message.send",
        },
    );
    assert!(matches!(states(&d)[..], [(11, OutboxState::Failed { .. })]));
    d.outbox_discard(11).unwrap();
    assert!(states(&d).is_empty());
}

#[test]
fn a_community_left_takes_its_posts_and_their_file_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    post(&mut d, 12);
    d.removed(
        COMMUNITY,
        zaun_community_protocol::event::RemovalReason::Left,
    );
    assert!(states(&d).is_empty());
    let (mut again, _) = driver(&client, &store);
    again.restore();
    assert!(
        states(&again).is_empty(),
        "nothing comes back after a restart"
    );
    assert!(
        crate::store::Store::new(&store)
            .get_private(&COMMUNITY, "outbox.json")
            .is_none(),
        "the post's text is not left on disk"
    );
}

/// A reply with mentions and a sticker, posted through the outbox as `pending`.
fn rich_post(d: &mut Driver, pending: u64) -> (Prepared, message::Send) {
    use zaun_community_protocol::ids::{ExpressionId, MessageId, RoleId};

    let body = message::Send {
        components: Vec::new(),
        flags: None,
        content: "look".into(),
        reply_to: Some(MessageId::from_bytes([3; 16])),
        mentions: Some(Mentions {
            everyone: false,
            members: vec![MemberId::from_bytes([4; 16])],
            roles: vec![RoleId::from_bytes([5; 16])],
        }),
        attachments: vec![],
        embeds: Vec::new(),
        sticker_ids: vec![ExpressionId::from_bytes([6; 16])],
        sealed: None,
    };
    let p = Prepared::new(&body, Some(COMMUNITY), Some(CHANNEL)).unwrap();
    d.on_request(Request::Post {
        prepared: Box::new(p.clone()),
        post: PendingPost {
            pending,
            channel: CHANNEL,
            author: MemberId::from_bytes([9; 16]),
            content: body.content.clone(),
            embeds: Vec::new(),
            reply_to: body.reply_to,
            mentions: body.mentions.clone().unwrap_or_default(),
            stickers: body.sticker_ids.clone(),
        },
        created: 1_000,
    });
    (p, body)
}

#[test]
fn a_reply_with_mentions_and_stickers_shows_them_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let (_, body) = rich_post(&mut d, 13);
    drop(d);
    let (mut again, _) = driver(&client, &store);
    again.restore();
    let shown = again.outbox_view.lock().unwrap()[0].clone();
    assert_eq!(
        (shown.reply_to, Some(shown.mentions), shown.stickers),
        (body.reply_to, body.mentions, body.sticker_ids)
    );
}

#[test]
fn a_reply_with_mentions_and_stickers_carries_them_in_its_sent_event() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);
    let (p, body) = rich_post(&mut d, 14);
    d.links
        .get_mut(&STALE)
        .unwrap()
        .waiters
        .insert(p.request_id, Waiter::Outbox(14));
    let ok = serde_json::json!({ "message_id": "AQEBAQEBAQEBAQEBAQEBAQ", "sequence": 4, "timestamp": 5 });
    d.on_session(
        STALE,
        ClientEvent::Response(Response {
            request_id: p.request_id,
            kind: "message.send",
            result: Ok(serde_json::value::to_raw_value(&ok).unwrap()),
        }),
    );
    let sent = events.try_iter().find_map(|e| match e {
        Event::Sent { message, .. } => Some(message),
        _ => None,
    });
    let sent = sent.expect("sent");
    assert_eq!(
        (sent.reply_to, Some(sent.mentions), sent.stickers),
        (body.reply_to, body.mentions, body.sticker_ids)
    );
}
