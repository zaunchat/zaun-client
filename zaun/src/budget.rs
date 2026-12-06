//! The frame text one SimpleX message always carries: the same rule as `zaun-host`'s budget.

use simplex_client::limits::{MAX_ENCODED_MSG_LENGTH, MAX_ENCODED_MSG_LENGTH_PQ};

/// Bytes kept for the `x.msg.new` wrapper around a frame text (the host reserves the same).
const WRAPPER_RESERVE: usize = 256;

/// The largest frame text, in bytes as written inside the JSON string that carries it
/// (`framing::escaped_len`: every `"` or `\` counts twice), that one message always carries,
/// uncompressed even to a post-quantum connection: 13 124.
pub const TEXT_BUDGET: usize = MAX_ENCODED_MSG_LENGTH_PQ - WRAPPER_RESERVE;

const _: () = assert!(TEXT_BUDGET + WRAPPER_RESERVE <= MAX_ENCODED_MSG_LENGTH_PQ);
const _: () = assert!(TEXT_BUDGET + WRAPPER_RESERVE <= MAX_ENCODED_MSG_LENGTH);
const _: () = assert!(TEXT_BUDGET >= zaun_community_protocol::framing::MIN_BUDGET);
// The protocol's default, which zaun-host checks against the same SimpleX limits.
const _: () = assert!(TEXT_BUDGET == zaun_community_protocol::client::DEFAULT_TEXT_BUDGET);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire;
    use simplex_client::chat::container::MsgContainer;
    use simplex_client::chat::{ChatEvent, ChatMessage, app_data, encode_chat_message};

    fn fits(text: &str) -> bool {
        let content = app_data::content(wire::DATA_TAG, &wire::data(text), wire::FALLBACK_TEXT);
        let mut container = MsgContainer::simple(content);
        container.ttl = Some(i64::MAX);
        let msg = ChatMessage::new(ChatEvent::MsgNew(container)).unwrap();
        msg.to_json().unwrap().len() <= MAX_ENCODED_MSG_LENGTH
            && encode_chat_message(&msg, true).is_ok()
            && encode_chat_message(&msg, false).is_ok()
    }

    #[test]
    fn a_frame_text_at_the_budget_is_sent() {
        assert_eq!(TEXT_BUDGET, 13_124, "the same budget as zaun-host");
        assert!(fits(&"\"".repeat(TEXT_BUDGET / 2)));
        assert!(fits(&"\\".repeat(TEXT_BUDGET / 2)));
        assert!(fits(&"\u{1}".repeat(TEXT_BUDGET / 6)));
        assert!(fits(&"x".repeat(TEXT_BUDGET)));
        assert!(fits(&"日".repeat(TEXT_BUDGET / 3)));
    }
}
