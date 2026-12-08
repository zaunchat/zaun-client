//! Preparing a member avatar for `member.avatar.set` (specification §8.3 "Avatars"): its
//! metadata stripped and checked as the host will check it, so a refusal is found before any
//! upload. Resizing is the app's: a still avatar is 64–512 px square (WebP, PNG or JPEG), an
//! animated one at most 256 px square (WebP or GIF).

use serde::Serialize;
use zaun_community_protocol::avatar::{Declared, check, check_declared};
use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::expression::{Format, inspect_as, strip};

use crate::error::{Error, Result};

/// Every format an avatar may have; [`check`] narrows it by still or animated.
const AVATAR_FORMATS: &[Format] = &[Format::Webp, Format::Png, Format::Gif, Format::Jpeg];

/// An avatar image ready to upload, and what `member.avatar.set` declares of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedAvatar {
    /// The bytes, without metadata.
    pub bytes: Vec<u8>,
    /// Their SHA3-256.
    pub sha3_256: [u8; 32],
    /// What `member.avatar.set` names.
    pub image: AvatarImage,
}

/// `member.avatar.set`'s `image`, as the bytes' header says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AvatarImage {
    /// The media type of the bytes.
    pub mime: &'static str,
    /// SHA3-256, base64url.
    pub sha3_256: String,
    /// Pixels.
    pub width: u32,
    /// Pixels (equal to `width`).
    pub height: u32,
    /// More than one frame.
    pub animated: bool,
}

/// Strips `bytes` (declared `mime`) and checks them as the avatar the header describes.
///
/// # Errors
/// [`Error::Image`] naming why the host would refuse it: another format, not square, a side
/// out of range, too many bytes, or a broken container.
pub fn prepare_avatar(bytes: &[u8], mime: &str) -> Result<PreparedAvatar> {
    let bad = |why: String| Error::Image(why);
    let bytes = strip(bytes).map_err(|e| bad(e.to_string()))?;
    let info = inspect_as(&bytes, mime, AVATAR_FORMATS).map_err(|e| bad(e.to_string()))?;
    let declared = Declared {
        mime: info.format.mime(),
        width: info.width,
        height: info.height,
        animated: info.animated,
    };
    check_declared(declared).map_err(|field| {
        bad(match field {
            "mime" if info.animated => "an animated avatar is WebP or GIF".to_owned(),
            "mime" => "a still avatar is WebP, PNG or JPEG".to_owned(),
            "width" if info.animated => "an animated avatar is at most 256 px a side".to_owned(),
            "width" => "a still avatar is 64–512 px a side".to_owned(),
            _ => "an avatar is square".to_owned(),
        })
    })?;
    check(&bytes, declared).map_err(|e| bad(e.to_string()))?;
    let sha3_256 = content_hash(&bytes);
    Ok(PreparedAvatar {
        image: AvatarImage {
            mime: info.format.mime(),
            sha3_256: zaun_community_protocol::b64::encode(&sha3_256),
            width: info.width,
            height: info.height,
            animated: info.animated,
        },
        sha3_256,
        bytes,
    })
}
