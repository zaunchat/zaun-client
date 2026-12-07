//! Tests of the client's expression parts: the catalogue, the image cache, assembling
//! fetched images, preparing uploads and rendering text.

mod catalogue;
mod images;
mod quota;
mod render;
mod sticker_tag;

use zaun_community_protocol::command::object::{Expression, ExpressionKind};
use zaun_community_protocol::ids::ExpressionId;

/// An emoji or sticker with image `image`.
pub(super) fn expression(n: u8, kind: ExpressionKind, name: &str, image: &[u8]) -> Expression {
    Expression {
        expression_id: ExpressionId::from_bytes([n; 16]),
        kind,
        name: name.into(),
        animated: false,
        mime: "image/png".into(),
        sha3_256: zaun_community_protocol::crypto::content_hash(image).to_vec(),
        size: image.len() as u64,
        width: 8,
        height: 8,
        description: None,
        tag: None,
        created_at: 1,
    }
}

/// A minimal `w`×`h` PNG.
pub(super) fn png(w: u32, h: u32, fill: u8) -> Vec<u8> {
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
        out
    };
    let mut ihdr = w.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(chunk(b"IHDR", &ihdr));
    out.extend(chunk(b"tEXt", b"Comment\0secret"));
    out.extend(chunk(b"IDAT", &[fill; 8]));
    out.extend(chunk(b"IEND", &[]));
    out
}
