//! Preparing a banner for `member.profile.set` or `community.update` (specification §8.3
//! "Profiles", §8.1 "Community pictures"): its metadata stripped and checked as the host will
//! check it, so a refusal is found before any upload. Resizing and cropping are the app's: a
//! banner is three times as wide as it is high; a still one is WebP, PNG or JPEG, 300–1500 px
//! wide, ≤ 512 KiB; an animated one WebP or GIF, 300–960 px wide, ≤ 1 MiB.

use zaun_community_protocol::avatar::Declared;
use zaun_community_protocol::banner::{check, check_declared};
use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::expression::{Format, inspect_as, strip};

use super::avatar::{AvatarImage, PreparedAvatar};
use crate::error::{Error, Result};

/// Every format a banner may have; [`check`] narrows it by still or animated.
const BANNER_FORMATS: &[Format] = &[Format::Webp, Format::Png, Format::Gif, Format::Jpeg];

/// Strips `bytes` (declared `mime`) and checks them as the banner the header describes. The
/// result's `image` is what `member.profile.set`'s (or `community.update`'s) `banner` declares.
///
/// # Errors
/// [`Error::Image`] naming why the host would refuse it: another format, not 3:1, a width out
/// of range, too many bytes, or a broken container.
pub fn prepare_banner(bytes: &[u8], mime: &str) -> Result<PreparedAvatar> {
    let bad = |why: String| Error::Image(why);
    let bytes = strip(bytes).map_err(|e| bad(e.to_string()))?;
    let info = inspect_as(&bytes, mime, BANNER_FORMATS).map_err(|e| bad(e.to_string()))?;
    let declared = Declared {
        mime: info.format.mime(),
        width: info.width,
        height: info.height,
        animated: info.animated,
    };
    check_declared(declared).map_err(|field| {
        bad(match field {
            "mime" if info.animated => "an animated banner is WebP or GIF".to_owned(),
            "mime" => "a still banner is WebP, PNG or JPEG".to_owned(),
            "width" if info.animated => {
                "an animated banner is 300–960 px wide, a multiple of 3".to_owned()
            }
            "width" => "a still banner is 300–1500 px wide, a multiple of 3".to_owned(),
            _ => "a banner is three times as wide as it is high".to_owned(),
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
