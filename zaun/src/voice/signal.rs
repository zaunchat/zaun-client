//! What one participant says to another through `voice.signal`, as small JSON: its media
//! connection's SDP offer or answer (candidates included), and that it installed the other's
//! new keys. The stay seals it to the other's key package and signs it (ADR-0018 §6), so the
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
    },
    /// The answer to an offer.
    Answer {
        /// The SDP, its candidates included.
        sdp: String,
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
        };
        let bytes = s.encode().unwrap();
        assert_eq!(Signal::decode(&bytes), Some(s));
        assert_eq!(Signal::decode(b"{\"t\":\"nonsense\"}"), None);
        let keyed = Signal::Keyed { epoch: 7 };
        assert_eq!(keyed.encode().unwrap(), br#"{"t":"keyed","epoch":7}"#);
        let big = Signal::Answer {
            sdp: "x".repeat(SIGNAL_PAYLOAD_MAX),
        };
        assert_eq!(big.encode(), None);
    }
}
