//! The catalogue against the welcome's limits, and the stickers a post may carry.

use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::command::session::HostExpressions;
use zaun_community_protocol::ids::{CommunityId, ExpressionId, MemberId};

use super::expression;
use crate::cache::CommunityData;
use crate::error::Error;
use crate::expressions::ExpressionQuota;

fn community() -> CommunityData {
    let mut c = CommunityData::new(
        CommunityId::from_bytes([1; 32]),
        MemberId::from_bytes([2; 16]),
        false,
    );
    for e in [
        expression(1, ExpressionKind::Emoji, "wave", b"wave"),
        expression(2, ExpressionKind::Emoji, "wave_too", b"wave"),
        expression(3, ExpressionKind::Sticker, "cat", b"a cat sticker"),
        expression(4, ExpressionKind::Sticker, "dog", b"a dog"),
        expression(5, ExpressionKind::Sticker, "owl", b"an owl"),
        expression(6, ExpressionKind::Sticker, "fox", b"a fox"),
    ] {
        c.expressions.insert(e.expression_id, e);
    }
    c
}

const fn id(n: u8) -> ExpressionId {
    ExpressionId::from_bytes([n; 16])
}

#[test]
fn the_quota_counts_each_kind_and_an_image_two_expressions_share_once() {
    let mut c = community();
    assert_eq!(c.expression_quota(), None, "no welcome named limits yet");
    c.expression_limits = Some(HostExpressions {
        max_emojis: 50,
        max_stickers: 5,
        max_bytes: 1000,
    });
    let images = (b"wave".len() + b"a cat sticker".len() + b"a dog".len())
        + (b"an owl".len() + b"a fox".len());
    assert_eq!(
        c.expression_quota(),
        Some(ExpressionQuota {
            emojis: 2,
            max_emojis: 50,
            stickers: 4,
            max_stickers: 5,
            bytes: images as u64,
            max_bytes: 1000,
        })
    );
}

#[test]
fn a_post_carries_at_most_three_distinct_stickers_of_its_community() {
    let c = community();
    assert!(c.check_stickers(&[]).is_ok());
    assert!(c.check_stickers(&[id(3), id(4), id(5)]).is_ok());
    let refused = |ids: &[ExpressionId]| match c.check_stickers(ids) {
        Err(Error::Protocol(e)) => e,
        other => panic!("{ids:?} not refused: {other:?}"),
    };
    assert!(refused(&[id(3), id(4), id(5), id(6)]).contains("at most 3"));
    assert!(refused(&[id(3), id(3)]).contains("twice"));
    assert!(refused(&[id(1)]).contains("emoji"));
    assert!(refused(&[id(9)]).contains("not a sticker of this community"));
}
