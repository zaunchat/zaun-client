use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::command::sync::{PageCursor, SnapshotItem, SnapshotPage};
use zaun_community_protocol::event::{Event, ExpressionChanged, ExpressionDeleted};
use zaun_community_protocol::ids::{CommunityId, MemberId};

use super::expression;
use crate::cache::CommunityData;

fn data() -> CommunityData {
    CommunityData::new(
        CommunityId::from_bytes([1; 32]),
        MemberId::from_bytes([2; 16]),
        false,
    )
}

fn page(items: Vec<u8>, rev: &str, next: bool) -> SnapshotPage {
    SnapshotPage {
        as_of_member_seq: 1,
        items: items
            .into_iter()
            .map(|n| {
                let e = expression(n, ExpressionKind::Emoji, &format!("e{n}"), &[n]);
                SnapshotItem::Expression(Box::new(e))
            })
            .collect(),
        next: next.then_some(PageCursor([0; 16])),
        rev: Some(rev.into()),
    }
}

#[test]
fn a_catalogue_over_pages_is_swapped_in_at_the_last_one() {
    let mut d = data();
    assert!(!d.expressions_page(&page(vec![1, 2], "r1", true)));
    assert!(d.expressions.is_empty());
    assert!(d.expressions_page(&page(vec![3], "r1", false)));
    assert_eq!(d.expressions.len(), 3);
    assert_eq!(d.expressions_rev.as_deref(), Some("r1"));
}

#[test]
fn an_empty_page_naming_the_held_revision_keeps_the_catalogue() {
    let mut d = data();
    d.expressions_page(&page(vec![1, 2], "r1", false));
    assert!(!d.expressions_page(&page(vec![], "r1", false)));
    assert_eq!(d.expressions.len(), 2);
    // Another revision with no items: the catalogue is now empty.
    assert!(d.expressions_page(&page(vec![], "r2", false)));
    assert!(d.expressions.is_empty());
}

#[test]
fn events_change_the_catalogue_and_its_revision() {
    let mut d = data();
    let e = expression(1, ExpressionKind::Emoji, "wave", b"x");
    d.apply(&Event::ExpressionCreated(Box::new(ExpressionChanged {
        expression: e.clone(),
        rev: "a".into(),
    })));
    assert_eq!(
        d.emoji_named("wave").map(|x| x.expression_id),
        Some(e.expression_id)
    );
    assert_eq!(d.emojis_starting("wa", 5).len(), 1);
    d.apply(&Event::ExpressionDeleted(ExpressionDeleted {
        expression_id: e.expression_id,
        kind: e.kind,
        rev: "b".into(),
    }));
    assert!(d.expressions.is_empty());
    assert_eq!(d.expressions_rev.as_deref(), Some("b"));
}

#[test]
fn image_fetch_sizes_include_large_avatars_and_follow_member_updates() {
    use zaun_community_protocol::{b64, command::object::Member, crypto::content_hash};
    let mut d = data();
    let hash = content_hash(b"avatar");
    let member: Member = serde_json::from_value(serde_json::json!({
        "member_id": d.me, "display_name": "Member", "joined_at": 1, "role_ids": [],
        "avatar": {"hash": b64::encode(&hash), "mime": "image/gif", "size": 1_000_000,
            "width": 256, "height": 256, "animated": true}
    }))
    .unwrap();
    d.apply(&Event::MemberUpdated(member.clone()));
    assert_eq!(d.image_size(&hash), Some(1_000_000));
    let mut removed = member;
    removed.avatar = None;
    d.apply(&Event::MemberUpdated(removed));
    assert_eq!(d.image_size(&hash), None);
    let e = expression(3, ExpressionKind::Sticker, "Avatar", b"avatar");
    d.expressions.insert(e.expression_id, e.clone());
    assert_eq!(d.image_size(&hash), Some(e.size));
}
