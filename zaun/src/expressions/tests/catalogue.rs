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
