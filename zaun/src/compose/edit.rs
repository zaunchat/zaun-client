//! Editing: check the new embeds here (an edit uploads nothing), then send one `message.edit`
//! with the text, and embeds and mentions only when the edit changes them.

use serde_json::{Value, json};
use zaun_community_protocol::command::message;
use zaun_community_protocol::command::object::{Embed, Mentions};
use zaun_community_protocol::ids::{AttachmentId, ChannelId, CommunityId, MessageId};

use super::options::EditMessage;
use super::post::json_of;
use crate::client::Client;
use crate::embed;
use crate::error::{Error, Result};

/// What an edit sent: the embeds and mentions it set, `None` for those it left as they were.
#[derive(Debug)]
pub(crate) struct Edited {
    pub(crate) embeds: Option<Vec<Embed>>,
    pub(crate) mentions: Option<Mentions>,
}

/// `o`'s new embeds in the protocol's shape; each picture must be an attachment already.
fn new_embeds(o: &EditMessage) -> Result<Option<Vec<Embed>>> {
    let Some(list) = &o.embeds else {
        return Ok(None);
    };
    list.iter()
        .map(|b| {
            b.to_embed().ok_or_else(|| {
                Error::Protocol(
                    "embeds: an edit uploads nothing; a picture must be an attachment the \
                     message already has"
                        .into(),
                )
            })
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

/// The `message.edit` body of `msg` with `content` and what `edited` changes.
fn body_of(msg: MessageId, content: &str, edited: &Edited) -> Result<Value> {
    let mentions = edited
        .mentions
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| Error::Protocol(format!("mentions: {e}")))?;
    let embeds = edited.embeds.as_deref().map(json_of).transpose()?;
    let edit = json!({ "content": content, "embeds": embeds, "mentions": mentions });
    Ok(crate::edit::body(&msg.to_b64(), &edit))
}

impl Client {
    /// Edits `msg` to `content` (the text the message is left with) and what `o` changes:
    /// new embeds, whose pictures must be among `attachments` (the message's own, when
    /// known), and new mentions. Answers what it set.
    ///
    /// # Errors
    /// A picture still to upload or a broken embed ([`Error::Protocol`]), a host without
    /// embeds ([`Error::Unsupported`]), or the host refused.
    pub(crate) fn edit_with(
        &self,
        community: CommunityId,
        channel: ChannelId,
        msg: MessageId,
        content: &str,
        o: &EditMessage,
        attachments: Option<&[AttachmentId]>,
    ) -> Result<Edited> {
        let edited = Edited {
            embeds: new_embeds(o)?,
            mentions: o.mentions_for(content),
        };
        if let Some(e) = &edited.embeds {
            embed::check(e, attachments)?;
            self.with_cache(|cache| embed::allowed(cache.get(&community), e))?;
        }
        let body = body_of(msg, content, &edited)?;
        if self.is_encrypted(community, channel) {
            self.send_sealed::<message::Edit>(community, channel, body)?;
            return Ok(edited);
        }
        self.command_json::<message::Edit>(community, Some(channel), body)?;
        Ok(edited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaun_community_protocol::ids::{MemberId, RoleId};

    use crate::mention;

    const MSG: MessageId = MessageId::from_bytes([5; 16]);
    const A: MemberId = MemberId::from_bytes([1; 16]);
    const R: RoleId = RoleId::from_bytes([2; 16]);

    fn body(o: &EditMessage, content: &str) -> Value {
        let edited = Edited {
            embeds: new_embeds(o).unwrap(),
            mentions: o.mentions_for(content),
        };
        body_of(MSG, content, &edited).unwrap()
    }

    #[test]
    fn an_edit_of_the_text_sends_neither_embeds_nor_mentions() {
        let text = format!("hi {}", mention::member(A));
        assert_eq!(
            body(&EditMessage::from(text.as_str()), &text),
            json!({ "message_id": MSG.to_b64(), "content": text })
        );
    }

    #[test]
    fn an_edit_sends_exactly_the_mentions_it_names() {
        let o = EditMessage::new()
            .mention_member(A)
            .mention_role(R)
            .clear_embeds();
        assert_eq!(
            body(&o, "kept"),
            json!({
                "message_id": MSG.to_b64(), "content": "kept", "embeds": [],
                "mentions": { "everyone": false, "members": [A.to_b64()], "roles": [R.to_b64()] },
            })
        );
        let cleared = body(&EditMessage::new().mentions(Mentions::default()), "x");
        assert_eq!(
            cleared["mentions"],
            json!({ "everyone": false, "members": [], "roles": [] })
        );
    }
}
