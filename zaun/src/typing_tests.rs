//! Typing state in the cache: named lists, anonymous counts, expiry, the channel's setting.

use serde_json::json;
use zaun_community_protocol::command::object::Channel;
use zaun_community_protocol::event::{ChannelDeleted, Event, TypingSignal};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId};
use zaun_community_protocol::model::TypingMode;

use crate::cache::CommunityData;
use crate::typing::{TYPING_SHOWN_MS, TypingNow};

const CH: ChannelId = ChannelId::from_bytes([7; 16]);
const ADA: MemberId = MemberId::from_bytes([1; 16]);

fn data() -> CommunityData {
    CommunityData::new(
        CommunityId::from_bytes([3; 32]),
        MemberId::from_bytes([9; 16]),
        false,
    )
}

fn channel(typing: &str) -> Channel {
    serde_json::from_value(json!({
        "channel_id": CH, "kind": { "t": "text" }, "name": "general", "topic": null,
        "parent_id": null, "position": 0, "slowmode_s": 0, "locked": false, "typing": typing,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "full" }, "history_rev": 1, "distribution": { "t": "direct_simplex" },
        "overrides": [], "config": {}
    }))
    .unwrap()
}

fn signal(member_ids: Vec<MemberId>, count: Option<u32>) -> TypingSignal {
    TypingSignal {
        channel_id: CH,
        member_ids,
        count,
        typing_seq: 0,
    }
}

fn list(member_ids: Vec<MemberId>, seq: u64) -> TypingSignal {
    TypingSignal {
        typing_seq: seq,
        ..signal(member_ids, None)
    }
}

const BOB: MemberId = MemberId::from_bytes([2; 16]);

#[test]
fn a_list_replaces_the_one_before_and_an_older_one_is_ignored() {
    let mut c = data();
    assert!(c.saw_typing(&list(vec![ADA, BOB], 10), 1_000));
    assert!(
        c.saw_typing(&list(vec![BOB], 12), 1_100),
        "replaced, not merged"
    );
    let named = |c: &CommunityData| match c.typing_in(&CH, 1_200) {
        Some(TypingNow::Named { member_ids }) => member_ids.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(named(&c), [BOB]);
    // A late list (it was sent before the one shown) changes nothing.
    assert!(!c.saw_typing(&list(vec![ADA, BOB], 11), 1_200));
    assert!(
        !c.saw_typing(&list(vec![ADA], 12), 1_200),
        "the same seq is not newer"
    );
    assert_eq!(named(&c), [BOB]);
    // The empty list clears it.
    assert!(c.saw_typing(&list(Vec::new(), 13), 1_300));
    assert!(c.typing_in(&CH, 1_300).is_none());
    // A new session starts afresh: a lower seq from it is taken.
    c.forget_typing();
    assert!(c.saw_typing(&list(vec![ADA], 5), 1_400));
}

#[test]
fn a_post_clears_its_author_from_a_named_list() {
    let mut c = data();
    c.saw_typing(&list(vec![ADA, BOB], 10), 1_000);
    c.posted(CH, ADA);
    assert_eq!(
        c.typing_in(&CH, 1_000),
        Some(&TypingNow::Named {
            member_ids: vec![BOB]
        })
    );
    c.posted(CH, BOB);
    assert!(c.typing_in(&CH, 1_000).is_none());
}

#[test]
fn a_named_signal_lists_members_and_an_anonymous_one_only_counts() {
    let mut c = data();
    c.saw_typing(&signal(vec![ADA], None), 1_000);
    assert_eq!(
        c.typing_in(&CH, 1_000),
        Some(&TypingNow::Named {
            member_ids: vec![ADA]
        })
    );
    c.saw_typing(&signal(Vec::new(), Some(3)), 2_000);
    let now = c.typing_in(&CH, 2_000).unwrap();
    assert_eq!(*now, TypingNow::Anonymous { count: 3 });
    assert_eq!(now.count(), 3);
    assert_eq!(
        serde_json::to_value(now).unwrap(),
        json!({ "kind": "anonymous", "count": 3 })
    );
}

#[test]
fn typing_stops_showing_after_the_window_and_with_the_channel() {
    let mut c = data();
    c.saw_typing(&signal(vec![ADA], None), 1_000);
    assert!(c.typing_in(&CH, 1_000 + TYPING_SHOWN_MS - 1).is_some());
    assert!(c.typing_in(&CH, 1_000 + TYPING_SHOWN_MS).is_none());
    c.saw_typing(&signal(vec![ADA], None), 9_000);
    c.apply(&Event::ChannelDeleted(ChannelDeleted {
        channel_id: CH,
        reason: None,
    }));
    assert!(c.typing.is_empty(), "the entry leaves with its channel");
}

#[test]
fn an_empty_signal_clears_and_the_mode_comes_from_the_channel() {
    let mut c = data();
    c.saw_typing(&signal(vec![ADA], None), 1_000);
    c.saw_typing(&signal(Vec::new(), None), 1_100);
    assert!(c.typing_in(&CH, 1_100).is_none());
    assert_eq!(c.typing_mode(&CH), TypingMode::Named, "unknown channel");
    c.channels.insert(CH, channel("off"));
    assert_eq!(c.typing_mode(&CH), TypingMode::Off);
    c.channels.insert(CH, channel("anonymous"));
    assert_eq!(c.typing_mode(&CH), TypingMode::Anonymous);
}
