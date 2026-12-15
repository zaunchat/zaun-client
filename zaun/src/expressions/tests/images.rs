use zaun_community_protocol::command::expression::{Fetched, FetchedPart};
use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::crypto::content_hash;

use super::png;
use crate::expressions::{ImageCache, Pieces, prepare};

#[test]
fn the_cache_keeps_only_images_matching_their_hash_and_evicts_the_least_recently_used() {
    let mut cache = ImageCache::new(10);
    let (a, b, c) = (vec![1u8; 4], vec![2u8; 4], vec![3u8; 4]);
    assert!(!cache.put(&content_hash(&b), a.clone()));
    assert!(cache.put(&content_hash(&a), a.clone()));
    assert!(cache.put(&content_hash(&b), b.clone()));
    cache.get(&content_hash(&a));
    assert!(cache.put(&content_hash(&c), c.clone()));
    assert!(cache.has(&content_hash(&a)), "used most recently");
    assert!(!cache.has(&content_hash(&b)), "evicted");
    assert!(cache.bytes() <= 10);
    assert!(cache.put(&content_hash(&[9u8; 11]), vec![9u8; 11]));
    assert!(
        !cache.has(&content_hash(&[9u8; 11])),
        "larger than the bound"
    );
}

fn part(image: &[u8], offset: usize, end: usize) -> FetchedPart {
    FetchedPart {
        sha3_256: content_hash(image).to_vec(),
        size: image.len() as u64,
        offset: offset as u64,
        data: image[offset..end].to_vec(),
    }
}

#[test]
fn pieces_become_an_image_only_when_whole_and_matching() {
    let image = vec![7u8; 100];
    let mut pieces = Pieces::default();
    let first = pieces.take(&Fetched {
        parts: vec![part(&image, 0, 60)],
        missing: vec![],
        files: vec![],
    });
    assert_eq!(first.more, vec![(content_hash(&image), 60)]);
    let last = pieces.take(&Fetched {
        parts: vec![part(&image, 60, 100)],
        missing: vec![],
        files: vec![],
    });
    assert_eq!(last.whole, vec![(content_hash(&image), image.clone())]);
    let mut forged = part(&image, 0, 100);
    forged.data[0] = 0;
    let bad = Pieces::default().take(&Fetched {
        parts: vec![forged],
        missing: vec![],
        files: vec![],
    });
    assert_eq!(bad.missing, vec![content_hash(&image)]);
}

#[test]
fn preparing_strips_metadata_and_refuses_what_the_host_would() {
    let raw = png(64, 64, 1);
    let ready = prepare(ExpressionKind::Emoji, &raw, "image/png").unwrap();
    assert!(ready.bytes.len() < raw.len(), "the text chunk is gone");
    assert_eq!(ready.sha3_256, content_hash(&ready.bytes));
    assert_eq!((ready.info.width, ready.mime), (64, "image/png"));
    assert!(prepare(ExpressionKind::Emoji, &png(200, 200, 1), "image/png").is_err());
    assert!(prepare(ExpressionKind::Sticker, &png(200, 200, 1), "image/png").is_ok());
    assert!(prepare(ExpressionKind::Sticker, &raw, "image/gif").is_err());
}

#[test]
fn avatars_strip_metadata_and_enforce_square_and_size_limits() {
    use crate::expressions::prepare_avatar;
    let raw = png(64, 64, 1);
    let prepared = prepare_avatar(&raw, "image/png").unwrap();
    assert!(prepared.bytes.len() < raw.len());
    assert_eq!(prepared.sha3_256, content_hash(&prepared.bytes));
    assert_eq!((prepared.image.width, prepared.image.height), (64, 64));
    assert!(prepare_avatar(&png(512, 512, 1), "image/png").is_ok());
    assert!(prepare_avatar(&png(32, 32, 1), "image/png").is_err());
    assert!(prepare_avatar(&png(513, 513, 1), "image/png").is_err());
    assert!(prepare_avatar(&png(64, 65, 1), "image/png").is_err());
    assert!(prepare_avatar(&raw, "image/jpeg").is_err());
}

#[test]
fn banners_strip_metadata_and_enforce_three_to_one_and_size_limits() {
    use crate::expressions::prepare_banner;
    let raw = png(900, 300, 1);
    let prepared = prepare_banner(&raw, "image/png").unwrap();
    assert_eq!(prepared.sha3_256, content_hash(&prepared.bytes));
    assert_eq!((prepared.image.width, prepared.image.height), (900, 300));
    assert!(prepare_banner(&png(1500, 500, 1), "image/png").is_ok());
    assert!(prepare_banner(&png(297, 99, 1), "image/png").is_err());
    assert!(prepare_banner(&png(1503, 501, 1), "image/png").is_err());
    assert!(prepare_banner(&png(900, 301, 1), "image/png").is_err());
    assert!(prepare_banner(&png(512, 512, 1), "image/png").is_err());
    assert!(prepare_banner(&raw, "image/jpeg").is_err());
}
