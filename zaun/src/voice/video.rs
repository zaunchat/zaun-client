//! Camera and screen-share frames on the wire (specification §8.12, "Video and screen
//! share"): VP8, one clear byte, then SFrame under the stay's media keys.
//!
//! A browser's VP8 depacketizer reads whether a frame is a key frame from the first payload
//! byte (bit 0, the VP8 frame tag's `P`), and a frame that starts with an SFrame header is
//! taken for a delta frame that never decodes. So each sealed frame starts with one byte that
//! says only that: `0x00` for a key frame, `0x01` for any other. The whole VP8 frame, its
//! first byte included, is sealed after it. The clear byte and the media kind are SFrame
//! metadata (authenticated, RFC 9605 §4.4.3), so neither can be changed, and a camera frame
//! never opens as a screen frame or as audio (whose metadata is empty).
//!
//! What a relay that could read the SRTP payload learns beyond audio: which frames are key
//! frames, which it could guess from their sizes anyway. Not the frame's dimensions, which
//! the VP8 key frame header carries and which stay sealed.

use serde::{Deserialize, Serialize};

/// Which of a member's two video streams a frame belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoKind {
    /// The camera (`self_video`).
    Camera,
    /// A screen or window share (`self_stream`).
    Screen,
}

impl VideoKind {
    /// Both kinds, in their m-line order: the first video m-line of an offer is the camera,
    /// the second the screen.
    pub const ALL: [Self; 2] = [Self::Camera, Self::Screen];

    /// The kind named `name` (`"camera"` or `"screen"`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "camera" => Some(Self::Camera),
            "screen" => Some(Self::Screen),
            _ => None,
        }
    }

    /// `"camera"` or `"screen"`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Screen => "screen",
        }
    }

    const fn tag(self) -> u8 {
        match self {
            Self::Camera => 1,
            Self::Screen => 2,
        }
    }
}

/// Labels video metadata apart from any other use of the media keys.
const LABEL: u8 = b'v';
/// The clear byte of a key frame.
const KEY: u8 = 0x00;
/// The clear byte of any other frame.
const DELTA: u8 = 0x01;

/// The SFrame metadata a `kind` frame with clear byte `clear` is sealed under.
pub(crate) const fn metadata(kind: VideoKind, clear: u8) -> [u8; 3] {
    [LABEL, kind.tag(), clear]
}

/// The clear byte for a VP8 frame: whether it is a key frame (`P` is 0). `None` for an empty
/// frame, which is not sent.
pub(crate) fn clear_byte(frame: &[u8]) -> Option<u8> {
    let first = *frame.first()?;
    Some(if first & 1 == 0 { KEY } else { DELTA })
}

/// Splits a frame from the wire into its clear byte and its SFrame part; `None` when the clear
/// byte is not one this sends.
pub(crate) fn split(wire: &[u8]) -> Option<(u8, &[u8])> {
    let (&clear, sealed) = wire.split_first()?;
    (clear == KEY || clear == DELTA).then_some((clear, sealed))
}

/// The wire form: the clear byte, then the sealed frame.
pub(crate) fn join(clear: u8, sealed: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sealed.len() + 1);
    out.push(clear);
    out.extend_from_slice(sealed);
    out
}

/// The mids of `sdp`'s first two video m-lines, in order: the camera's and the screen's.
#[cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "the browser reads its transceivers' order")
)]
pub(crate) fn video_mids(sdp: &str) -> Vec<String> {
    let mut mids = Vec::new();
    let mut in_video = false;
    for line in sdp.lines().map(str::trim_end) {
        if let Some(m) = line.strip_prefix("m=") {
            in_video = m.starts_with("video ");
        } else if in_video && let Some(mid) = line.strip_prefix("a=mid:") {
            mids.push(mid.to_owned());
            in_video = false;
        }
    }
    mids.truncate(VideoKind::ALL.len());
    mids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_video_m_line_is_the_camera_and_the_second_the_screen() {
        let sdp = "v=0\r\nm=audio 9 X 111\r\na=mid:0\r\nm=video 9 X 96\r\na=mid:1\r\n\
                   m=video 0 X 96\r\na=mid:2\r\nm=video 9 X 96\r\na=mid:3\r\n";
        assert_eq!(video_mids(sdp), vec!["1", "2"]);
        assert!(video_mids("v=0\r\nm=audio 9 X 111\r\na=mid:0\r\n").is_empty());
    }

    #[test]
    fn the_clear_byte_says_only_whether_a_frame_is_a_key_frame() {
        // A VP8 key frame tag (P = 0, version 0, shown, partition size bits) and a delta one.
        assert_eq!(clear_byte(&[0x50, 0x2a, 0x01, 0x9d]), Some(KEY));
        assert_eq!(clear_byte(&[0xd1, 0x09, 0x00]), Some(DELTA));
        assert_eq!(clear_byte(&[]), None);
        assert_eq!(split(&[KEY, 9, 9]), Some((KEY, &[9u8, 9][..])));
        assert_eq!(split(&[0x50, 9]), None, "a VP8 byte that was not sealed");
        assert_eq!(split(&[]), None);
        assert_eq!(join(DELTA, &[7, 8]), vec![DELTA, 7, 8]);
    }

    #[test]
    fn camera_screen_and_audio_metadata_differ() {
        assert_ne!(
            metadata(VideoKind::Camera, KEY),
            metadata(VideoKind::Screen, KEY)
        );
        assert_ne!(
            metadata(VideoKind::Camera, KEY),
            metadata(VideoKind::Camera, DELTA)
        );
        assert_eq!(VideoKind::from_name("screen"), Some(VideoKind::Screen));
        assert_eq!(VideoKind::from_name("audio"), None);
        assert_eq!(
            serde_json::to_string(&VideoKind::Camera).unwrap(),
            "\"camera\""
        );
    }
}
