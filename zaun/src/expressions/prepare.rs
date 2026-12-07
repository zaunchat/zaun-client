//! Preparing an image for `expression.create`: its metadata stripped (EXIF, XMP, text and
//! comment chunks) and checked as the host will check it, so a refusal is found before any
//! upload. Resizing is the app's: a browser draws the image at 128×128 (emoji) or
//! 320×320 (sticker) on a canvas and encodes it as WebP or PNG, which also drops metadata;
//! an animated GIF or APNG is sent as it is when it already fits.

use zaun_community_protocol::command::object::ExpressionKind;
use zaun_community_protocol::crypto::content_hash;
use zaun_community_protocol::expression::{ImageInfo, check_image, strip};

use crate::error::{Error, Result};

/// An image ready to upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The bytes, without metadata.
    pub bytes: Vec<u8>,
    /// Their media type, as the bytes are.
    pub mime: &'static str,
    /// Their SHA3-256.
    pub sha3_256: [u8; 32],
    /// What the header says.
    pub info: ImageInfo,
}

/// Strips `bytes` (declared `mime`) and checks them as an image for `kind`.
///
/// # Errors
/// [`Error::Image`] naming why the host would refuse it.
pub fn prepare(kind: ExpressionKind, bytes: &[u8], mime: &str) -> Result<Prepared> {
    let bytes = strip(bytes).map_err(|e| Error::Image(e.to_string()))?;
    let info = check_image(kind, &bytes, mime).map_err(|e| Error::Image(e.to_string()))?;
    Ok(Prepared {
        sha3_256: content_hash(&bytes),
        mime: info.format.mime(),
        bytes,
        info,
    })
}
