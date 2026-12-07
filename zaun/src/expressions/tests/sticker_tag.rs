//! A sticker's related emoji is optional (zaun-community 0.7.1, zaun-host 0.7.1).

use zaun_community_protocol::command::Validate;
use zaun_community_protocol::command::expression;
use zaun_community_protocol::command::object::ExpressionKind;

fn sticker(tag: Option<&str>) -> expression::Create {
    expression::Create {
        kind: ExpressionKind::Sticker,
        name: "Cat".into(),
        sha3_256: vec![7; 32],
        mime: "image/png".into(),
        description: None,
        tag: tag.map(str::to_owned),
    }
}

#[test]
fn a_sticker_with_its_related_emoji_is_sent_as_ever() {
    assert!(sticker(Some("😺")).validate().is_ok());
}

#[test]
#[ignore = "enable after the re-pin to zaun-community 0.7.1, whose protocol takes a sticker without a tag"]
fn a_sticker_without_a_related_emoji_is_sent() {
    assert!(sticker(None).validate().is_ok());
}
