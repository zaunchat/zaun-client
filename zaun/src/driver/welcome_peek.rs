//! The welcome's `expressions` limits (specification §6.2, §8.16), which the protocol crate's
//! verified welcome leaves out: read from the welcome frame itself while the session waits for
//! it, and taken only once the session verified a welcome with the same `host_challenge`.

use serde::Deserialize;
use zaun_community_protocol::command::session::HostExpressions;
use zaun_community_protocol::envelope::{Outcome, ResponseEnvelope};
use zaun_community_protocol::framing::{Inbound, Pushed, Reassembler, classify};
use zaun_community_protocol::ids::Challenge;
use zaun_community_protocol::limits::MAX_FRAME;

/// The part of `session.welcome` read here.
#[derive(Deserialize)]
struct Bits {
    host_challenge: Challenge,
    #[serde(default)]
    expressions: Option<HostExpressions>,
}

/// One connection's look at the frames before its welcome. Eviction: the reassembler is
/// bounded by the protocol's open-reassembly and frame limits, and is replaced (emptied) once
/// a welcome is taken; `seen` holds one welcome's bits.
#[derive(Debug, Default)]
pub(crate) struct WelcomePeek {
    reassembler: Reassembler,
    seen: Option<(Challenge, Option<HostExpressions>)>,
}

impl WelcomePeek {
    /// Reads `text` (a whole frame or a fragment) as a possible welcome.
    pub(crate) fn feed(&mut self, text: &str, now_ms: u64) {
        let json = match classify(text) {
            Inbound::Whole(json) if json.len() <= MAX_FRAME => json.to_owned(),
            Inbound::Fragment(f) => match self.reassembler.push(f, now_ms) {
                Pushed::Complete(json) => json,
                Pushed::Pending | Pushed::Duplicate | Pushed::Discarded(_) => return,
            },
            Inbound::Whole(_)
            | Inbound::NotProtocol
            | Inbound::UnknownPrefix
            | Inbound::MalformedFragment => return,
        };
        let Ok(envelope) = serde_json::from_str::<ResponseEnvelope>(&json) else {
            return;
        };
        let Outcome::Ok(body) = envelope.outcome else {
            return;
        };
        if let Ok(bits) = serde_json::from_str::<Bits>(body.get()) {
            self.seen = Some((bits.host_challenge, bits.expressions));
        }
    }

    /// The limits of the welcome the session verified (its `challenge`); `None` when that
    /// welcome named none or was not seen here. Not destructive: every caller that copies the
    /// welcome into the cache (a resume, a join, a move) reads the same limits; the next
    /// welcome's frame replaces them.
    pub(crate) fn limits(&mut self, challenge: &Challenge) -> Option<HostExpressions> {
        self.reassembler = Reassembler::default();
        let (seen, limits) = self.seen.as_ref()?;
        (seen == challenge).then_some(*limits).flatten()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const CHALLENGE: Challenge = Challenge::from_bytes([7; 32]);

    fn welcome(expressions: serde_json::Value) -> String {
        let body = json!({
            "host_challenge": CHALLENGE,
            "expressions": expressions,
            "capabilities": [],
        });
        let envelope = json!({
            "v": 1, "type": "response", "request_id": null, "ok": true, "body": body,
        });
        format!("zaun:1:{envelope}")
    }

    #[test]
    fn the_verified_welcomes_expression_limits_are_taken_whole_or_in_fragments() {
        let limits = json!({ "max_emojis": 50, "max_stickers": 5, "max_bytes": 1_048_576 });
        let expected = HostExpressions {
            max_emojis: 50,
            max_stickers: 5,
            max_bytes: 1_048_576,
        };
        let mut peek = WelcomePeek::default();
        peek.feed(&welcome(limits.clone()), 1);
        assert_eq!(peek.limits(&CHALLENGE), Some(expected));
        assert_eq!(
            peek.limits(&CHALLENGE),
            Some(expected),
            "read again by a second caller"
        );

        let text = welcome(limits);
        let json = text.strip_prefix("zaun:1:").unwrap();
        let (a, b) = json.split_at(json.len() / 2);
        let mut fresh = WelcomePeek::default();
        fresh.feed(&format!("zaun:1f:AAAAAAAAAAA:0:2:{a}"), 1);
        assert_eq!(
            fresh.limits(&CHALLENGE),
            None,
            "half a welcome is no welcome"
        );
        peek.feed(&format!("zaun:1f:AAAAAAAAAAA:0:2:{a}"), 1);
        peek.feed(&format!("zaun:1f:AAAAAAAAAAA:1:2:{b}"), 2);
        assert_eq!(peek.limits(&CHALLENGE), Some(expected));
    }

    #[test]
    fn limits_from_another_welcome_or_none_are_not_taken() {
        let mut peek = WelcomePeek::default();
        peek.feed(
            &welcome(json!({ "max_emojis": 1, "max_stickers": 1, "max_bytes": 1 })),
            1,
        );
        assert_eq!(peek.limits(&Challenge::from_bytes([8; 32])), None);
        peek.feed(&welcome(serde_json::Value::Null), 1);
        assert_eq!(peek.limits(&CHALLENGE), None, "a host that keeps none");
        peek.feed("not a frame", 1);
        assert_eq!(peek.limits(&CHALLENGE), None);
    }
}
