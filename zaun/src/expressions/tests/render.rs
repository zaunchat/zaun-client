use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::ids::{CommunityId, MemberId};

use super::expression;
use crate::cache::CommunityData;
use crate::expressions::{Piece, jumbo, render};

fn data() -> CommunityData {
    let mut d = CommunityData::new(
        CommunityId::from_bytes([1; 32]),
        MemberId::from_bytes([2; 16]),
        false,
    );
    let e = expression(1, ExpressionKind::Emoji, "wave", b"w");
    let s = expression(2, ExpressionKind::Sticker, "cat", b"c");
    d.expressions.insert(e.expression_id, e);
    d.expressions.insert(s.expression_id, s);
    d
}

#[test]
fn known_emoji_render_as_the_community_s_and_unknown_ones_as_their_name() {
    let d = data();
    let wave = d.emoji_named("wave").unwrap().clone();
    let gone = zaun_community_protocol::ids::ExpressionId::from_bytes([9; 16]).to_b64();
    let cat = zaun_community_protocol::ids::ExpressionId::from_bytes([2; 16]).to_b64();
    let text = format!("hi {} <:old:{gone}> <:cat:{cat}>", wave.markup());
    let pieces = render(&text, &d);
    assert_eq!(pieces[0], Piece::Text { text: "hi ".into() });
    assert_eq!(pieces[1], Piece::Emoji { expression: wave });
    assert_eq!(
        pieces[3],
        Piece::Missing {
            text: ":old:".into()
        }
    );
    // A sticker's id is not an emoji.
    assert_eq!(
        pieces[5],
        Piece::Missing {
            text: ":cat:".into()
        }
    );
}

#[test]
fn only_emoji_and_spaces_is_jumbo() {
    let d = data();
    let wave = d.emoji_named("wave").unwrap().markup();
    assert!(jumbo(&format!("{wave} {wave}"), &d));
    assert!(jumbo(&format!("{wave} 🎉👍🏽"), &d));
    assert!(!jumbo(&format!("{wave} hello"), &d));
    assert!(!jumbo("", &d));
    assert!(!jumbo(&wave.repeat(28), &d));
}
