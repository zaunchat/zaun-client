//! The `message.edit` body (specification §8.5): what an edit leaves out stays as it was.

use serde_json::{Value, json};

/// The `message.edit` body for `message` (its id, base64) from `{ content, embeds?,
/// mentions? }`. `embeds` and `mentions` go only when given: absent leaves them unchanged,
/// while `[]` removes every embed and an empty mentions set clears them, `@everyone` too.
pub(crate) fn body(message: &str, edit: &Value) -> Value {
    let mut body = json!({ "message_id": message, "content": edit["content"] });
    for key in ["embeds", "mentions"] {
        if !edit[key].is_null() {
            body[key] = edit[key].clone();
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaun_community_protocol::command::Validate;
    use zaun_community_protocol::command::message::Edit;
    use zaun_community_protocol::command::object::Mentions;
    use zaun_community_protocol::ids::{MemberId, MessageId, RoleId};

    const MESSAGE: MessageId = MessageId::from_bytes([5; 16]);
    const ADA: MemberId = MemberId::from_bytes([1; 16]);
    const STAFF: RoleId = RoleId::from_bytes([2; 16]);

    /// The body as the host reads it, checked by the protocol's own rules.
    fn as_host_reads(body: &Value) -> Edit {
        let edit: Edit = serde_json::from_value(body.clone()).unwrap();
        edit.validate().unwrap();
        edit
    }

    #[test]
    fn an_edit_without_mentions_sends_no_mentions_key_so_they_stay() {
        let id = MESSAGE.to_b64();
        let b = body(&id, &json!({ "content": "new", "mentions": null }));
        assert_eq!(b, json!({ "message_id": id, "content": "new" }));
        assert_eq!(as_host_reads(&b).mentions, None);
    }

    #[test]
    fn an_edit_with_mentions_sends_them_exactly_and_an_empty_set_clears() {
        let id = MESSAGE.to_b64();
        let named = json!({ "everyone": true, "members": [ADA.to_b64()],
                            "roles": [STAFF.to_b64()] });
        let b = body(
            &id,
            &json!({ "content": "hi", "embeds": [], "mentions": named }),
        );
        assert_eq!(
            b,
            json!({ "message_id": id, "content": "hi", "embeds": [], "mentions": named })
        );
        let read = as_host_reads(&b);
        assert_eq!(read.embeds, Some(Vec::new()));
        assert_eq!(
            read.mentions,
            Some(Mentions {
                everyone: true,
                members: vec![ADA],
                roles: vec![STAFF],
            })
        );
        let none = json!({ "everyone": false, "members": [], "roles": [] });
        let cleared = body(&id, &json!({ "content": "hi", "mentions": none }));
        assert_eq!(cleared["mentions"], none);
        assert_eq!(as_host_reads(&cleared).mentions, Some(Mentions::default()));
    }
}
