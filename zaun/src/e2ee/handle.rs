//! Encrypted channels on the client handle: whether a channel is encrypted, sealing what this
//! member writes outside the outbox (edits, posts with options), and history with the text this
//! member read.

use std::time::Duration;

use serde_json::Value;
use zaun_community_protocol::command::message::HistoryPage;
use zaun_community_protocol::command::object::Embed;
use zaun_community_protocol::crypto::mls::{SEALED_BODY_V1, SealedBody};
use zaun_community_protocol::ids::{ChannelId, CommunityId};

use crate::{Client, Error, Result};

/// Tries of a sealed command the host refuses for its epoch: the driver applies the group's
/// new commits in between.
const TRIES: u32 = 4;
const BETWEEN: Duration = Duration::from_millis(400);

impl Client {
    /// Whether `channel` of `community` is end-to-end encrypted, as the cache has it.
    pub(crate) fn is_encrypted(&self, community: CommunityId, channel: ChannelId) -> bool {
        self.with_cache(|cache| {
            cache
                .get(&community)
                .and_then(|c| c.channels.get(&channel))
                .is_some_and(|c| c.encrypted)
        })
    }

    /// Sends `body` (a `message.send` or `message.edit` body as JSON) to an encrypted channel:
    /// `content` and `embeds` go inside `sealed`, sealed for the group's epoch, and again for
    /// the next one while the host says the epoch moved on.
    ///
    /// # Errors
    /// [`Error::Protocol`] when this member has no keys for the channel yet; the host's refusal.
    pub(crate) fn send_sealed<B>(
        &self,
        community: CommunityId,
        channel: ChannelId,
        mut body: Value,
    ) -> Result<B::Response>
    where
        B: zaun_community_protocol::command::Body + Send + 'static,
        B::Response: serde::de::DeserializeOwned,
    {
        let content = body["content"].as_str().unwrap_or_default().to_owned();
        let embeds: Vec<Embed> = match body.get("embeds") {
            Some(e) if !e.is_null() => serde_json::from_value(e.clone())
                .map_err(|e| Error::Protocol(format!("embeds: {e}")))?,
            _ => Vec::new(),
        };
        let plain = SealedBody {
            v: SEALED_BODY_V1,
            content,
            embeds,
            files: Vec::new(),
        };
        body["content"] = Value::String(String::new());
        if let Some(obj) = body.as_object_mut() {
            obj.remove("embeds");
            obj.remove("components");
        }
        let mut tries = 0;
        loop {
            let sealed = self.e2ee_share().with(|s| {
                s.groups
                    .get(&community)
                    .map(|g| g.seal(channel, &plain))
            });
            let sealed = match sealed {
                Some(Ok(s)) => s,
                _ => {
                    return Err(Error::Protocol(
                        "no keys for this encrypted channel yet".into(),
                    ));
                }
            };
            body["sealed"] = serde_json::to_value(&sealed)
                .map_err(|e| Error::Protocol(format!("sealed: {e}")))?;
            match self.command_json::<B>(community, Some(channel), body.clone()) {
                Err(Error::Refused { code, .. })
                    if (code == "EPOCH_STALE" || code == "COMMIT_REQUIRED") && tries < TRIES =>
                {
                    tries += 1;
                    std::thread::sleep(BETWEEN);
                }
                other => return other,
            }
        }
    }

    /// Fills in the sealed messages of a history page with what this member read when they
    /// arrived; one it never read (sent before it was added) keeps an empty `content`.
    pub(crate) fn open_history(&self, community: CommunityId, page: &mut HistoryPage) {
        self.e2ee_share().with(|s| {
            let Some(plain) = s.plain.get(&community) else {
                return;
            };
            for m in &mut page.messages {
                if m.sealed.is_some()
                    && let Some(body) = plain.get(&m.message_id)
                {
                    m.content.clone_from(&body.content);
                    m.embeds.clone_from(&body.embeds);
                }
            }
        });
    }
}
