#![allow(clippy::unwrap_used, clippy::expect_used)]

use zaun_community_protocol::ids::{ChannelId, MemberId};

use super::*;

fn ada() -> MemberId {
    MemberId::from_bytes([1; 16])
}

fn general() -> ChannelId {
    ChannelId::from_bytes([2; 16])
}

struct Dir;

impl Directory for Dir {
    fn member_named(&self, name: &str) -> Option<MemberId> {
        name.eq_ignore_ascii_case("Ada Lovelace").then_some(ada())
    }
    fn channel_named(&self, name: &str) -> Option<ChannelId> {
        (name == "general").then_some(general())
    }
}

fn filters(p: &ParsedSearch) -> Vec<(FilterKey, String, (usize, usize))> {
    p.tokens
        .iter()
        .filter_map(|t| match t {
            Token::Filter { key, raw, span, .. } => Some((*key, raw.clone(), *span)),
            Token::Text { .. } => None,
        })
        .collect()
}

#[test]
fn filters_and_free_text_are_split_with_their_places() {
    let p = parse(r#"release FROM:"Ada Lovelace" has:link "big news" in:#general notes"#);
    assert_eq!(p.text, r#"release "big news" notes"#);
    assert_eq!(
        filters(&p),
        [
            (FilterKey::From, "Ada Lovelace".to_owned(), (8, 27)),
            (FilterKey::Has, "link".to_owned(), (28, 36)),
            (FilterKey::In, "#general".to_owned(), (48, 59)),
        ]
    );
    assert_eq!(p.typing, Some((None, "notes".to_owned())));
}

#[test]
fn links_and_unknown_keys_stay_text() {
    let p = parse("see https://example.org/a:b and color:red");
    assert!(filters(&p).is_empty());
    assert_eq!(p.text, "see https://example.org/a:b and color:red");
}

#[test]
fn the_filter_being_typed_is_reported_for_autocomplete() {
    assert_eq!(
        parse("hello from:ad").typing,
        Some((Some(FilterKey::From), "ad".to_owned()))
    );
    assert_eq!(
        parse("in:").typing,
        Some((Some(FilterKey::In), String::new()))
    );
    assert_eq!(parse("from:ada ").typing, None, "a space ends it");
    let spans = parse("🎉 has:").tokens;
    let Token::Filter { span, value, .. } = &spans[1] else {
        panic!("{spans:?}")
    };
    assert_eq!(*span, (2, 6), "spans count scalars");
    assert_eq!(*value, Err(ValueError::Empty));
}

#[test]
fn values_are_typed_and_what_zaun_lacks_says_so() {
    let value = |q: &str| match &parse(q).tokens[0] {
        Token::Filter { value, .. } => value.clone(),
        Token::Text { .. } => panic!("{q} is text"),
    };
    assert_eq!(value("has:Image"), Ok(FilterValue::Has(HasKind::Image)));
    assert_eq!(value("has:poll"), Err(ValueError::Unsupported));
    assert_eq!(value("has:pizza"), Err(ValueError::Invalid));
    assert_eq!(
        value("authorType:bot"),
        Ok(FilterValue::AuthorType(AuthorType::Bot))
    );
    assert_eq!(value("authortype:webhook"), Err(ValueError::Unsupported));
    assert_eq!(value("pinned:true"), Ok(FilterValue::Pinned(true)));
    assert_eq!(value("before:2026-02-30"), Err(ValueError::Invalid));
    let id = ada().to_b64();
    assert_eq!(
        value(&format!("from:{id}")),
        Ok(FilterValue::Member(Named::Id(ada())))
    );
    assert_eq!(
        value("mentions:@ada"),
        Ok(FilterValue::Member(Named::Name("ada".into())))
    );
}

#[test]
fn a_parsed_bar_resolves_names_and_local_days() {
    let p = parse(r#"from:"ada lovelace" in:general during:2026-12-07 notes"#);
    let q = p.to_query(&Dir, 120).unwrap();
    let b = q.body();
    assert_eq!(b.content.as_deref(), Some("notes"));
    assert_eq!(
        (b.author_ids.as_slice(), b.channel_ids.as_slice()),
        ([ada()].as_slice(), [general()].as_slice())
    );
    // 2026-12-07 00:00 at UTC+2 is 2026-12-06 22:00 UTC.
    let start = 1_796_601_600_000 - 7_200_000;
    assert_eq!(
        (b.after, b.before),
        (Some(start - 1), Some(start + 86_400_000))
    );
    let q = parse("before:2026-12-07 after:2026-12-01")
        .to_query(&Dir, 0)
        .unwrap();
    assert_eq!(q.body().before, Some(1_796_601_600_000));
    assert_eq!(q.body().after, Some(1_796_169_600_000 - 1));
    q.check().unwrap();
}

#[test]
fn a_bar_that_names_nothing_or_what_zaun_lacks_is_refused_with_its_place() {
    let err = |q: &str| parse(q).to_query(&Dir, 0).unwrap_err();
    assert_eq!(
        err("x from:nobody"),
        ResolveError::Unknown {
            key: "from",
            raw: "nobody".into(),
            span: (2, 13)
        }
    );
    assert!(matches!(
        err("pinned:true"),
        ResolveError::Unsupported { key: "pinned", .. }
    ));
    assert!(matches!(err("has:poll"), ResolveError::Unsupported { .. }));
    assert!(matches!(
        err("in:"),
        ResolveError::Invalid { key: "in", .. }
    ));
}

#[test]
fn the_builder_adds_each_filter_once_and_checks_like_the_host() {
    let q = SearchQuery::new()
        .from(ada())
        .from(ada())
        .has(HasKind::File)
        .has(HasKind::File);
    assert_eq!((q.body().author_ids.len(), q.body().has.len()), (1, 1));
    assert!(
        SearchQuery::new().text("  ").check().is_err(),
        "nothing to look for"
    );
    assert!(SearchQuery::new().text("x").limit(26).check().is_err());
    let q = SearchQuery::new()
        .text("x")
        .before(10)
        .before(20)
        .after(1)
        .after(0);
    assert_eq!((q.body().before, q.body().after), (Some(10), Some(1)));
}

#[test]
fn a_prefix_shorter_than_three_scalars_is_an_invalid_chip_and_no_query() {
    let p = parse("release ab* été* from:ada");
    let errors: Vec<Option<ValueError>> = p
        .tokens
        .iter()
        .filter_map(|t| match t {
            Token::Text { error, .. } => Some(*error),
            Token::Filter { .. } => None,
        })
        .collect();
    assert_eq!(errors, [None, Some(ValueError::Invalid), None]);
    assert_eq!(
        p.to_query(&Dir, 0).unwrap_err(),
        ResolveError::ShortPrefix {
            raw: "ab*".into(),
            span: (8, 11)
        }
    );
    // Quoted, it is a phrase, not a prefix.
    parse(r#""ab*""#)
        .to_query(&Dir, 0)
        .unwrap()
        .check()
        .unwrap();
    parse("abc*").to_query(&Dir, 0).unwrap().check().unwrap();
    // A typed query is checked as the host checks it.
    assert!(SearchQuery::new().text("a*").check().is_err());
}
