//! What one participant says to another through `voice.signal`, as small JSON: its media
//! connection's SDP offer or answer (candidates included), whether that connection carries
//! video, and that it installed the other's new keys. The stay seals it to the other's key package and signs it (ADR-0018 §6), so the
//! host relays it without reading it.

use serde::{Deserialize, Serialize};
use zaun_community_protocol::crypto::voice::SIGNAL_PAYLOAD_MAX;

/// One signalling message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub(crate) enum Signal {
    /// The newcomer's offer to a participant already in the channel.
    Offer {
        /// The SDP, its candidates included.
        sdp: String,
        /// Its second and third m-lines are this member's camera and screen (VP8, sealed as
        /// [`super::video`] says). Older clients leave it out, and ignore it.
        #[serde(default, skip_serializing_if = "is_false")]
        video: bool,
    },
    /// The answer to an offer.
    Answer {
        /// The SDP, its candidates included.
        sdp: String,
        /// This side takes the offer's camera and screen m-lines and sends its own on them:
        /// only then is video sent on the connection. Older clients and bots leave it out.
        #[serde(default, skip_serializing_if = "is_false")]
        video: bool,
    },
    /// A candidate found after the description (`a=candidate:` value).
    Candidate {
        /// The candidate line without `a=`.
        c: String,
    },
    /// The keys of `epoch`, which the participant this goes to sent, are installed: it may
    /// seal with them for the one that says so.
    Keyed {
        /// That participant's epoch.
        epoch: u32,
    },
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if"
)]
const fn is_false(b: &bool) -> bool {
    !*b
}

impl Signal {
    /// The bytes to seal for `voice.signal`, or `None` above what one signal seals.
    pub(crate) fn encode(&self) -> Option<Vec<u8>> {
        let bytes = serde_json::to_vec(self).ok()?;
        (bytes.len() <= SIGNAL_PAYLOAD_MAX).then_some(bytes)
    }

    /// Reads a peer's signal; anything else is `None`.
    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_round_trip_and_oversized_ones_are_not_sent() {
        let s = Signal::Offer {
            sdp: "v=0\r\n".into(),
            video: false,
        };
        let bytes = s.encode().unwrap();
        assert_eq!(Signal::decode(&bytes), Some(s));
        assert_eq!(Signal::decode(b"{\"t\":\"nonsense\"}"), None);
        let keyed = Signal::Keyed { epoch: 7 };
        assert_eq!(keyed.encode().unwrap(), br#"{"t":"keyed","epoch":7}"#);
        let big = Signal::Answer {
            sdp: "x".repeat(SIGNAL_PAYLOAD_MAX),
            video: false,
        };
        assert_eq!(big.encode(), None);
    }

    #[test]
    fn the_video_flag_is_left_out_unless_set_and_older_signals_still_read() {
        let old = Signal::Offer {
            sdp: "v=0".into(),
            video: false,
        };
        // Exactly what 0.11.0 and the host's bots send and read.
        assert_eq!(old.encode().unwrap(), br#"{"t":"offer","sdp":"v=0"}"#);
        let new = Signal::Answer {
            sdp: "v=0".into(),
            video: true,
        };
        assert_eq!(
            new.encode().unwrap(),
            br#"{"t":"answer","sdp":"v=0","video":true}"#
        );
        assert_eq!(
            Signal::decode(br#"{"t":"answer","sdp":"v=0"}"#),
            Some(Signal::Answer {
                sdp: "v=0".into(),
                video: false,
            })
        );
    }
}
