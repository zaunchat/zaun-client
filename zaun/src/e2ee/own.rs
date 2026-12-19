//! This member's own sealed messages: MLS never opens what its sender sealed, so what it seals is kept until its echo comes back, and the echo reads from there.

use std::collections::{HashMap, VecDeque};

use zaun_community_protocol::command::object::{Embed, Opaque};
use zaun_community_protocol::crypto::mls::SealedBody;
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, MessageId};

use super::{E2eeError, State};

/// How many sealed posts and edits wait for their echo at once.
pub const SENT_KEPT: usize = 256;

/// What this member sealed, by its sealed bytes, until its echo arrives.
#[derive(Debug, Default)]
pub struct Sent {
    map: HashMap<Vec<u8>, SealedBody>,
    /// Eviction: an entry leaves when its echo arrives; past [`SENT_KEPT`], the oldest (one
    /// sealed again for another epoch, or refused, never comes back).
    order: VecDeque<Vec<u8>>,
}

impl Sent {
    /// Keeps `body`, sealed as `sealed`, for its echo.
    pub fn keep(&mut self, sealed: &[u8], body: SealedBody) {
        if self.map.insert(sealed.to_vec(), body).is_none() {
            self.order.push_back(sealed.to_vec());
        }
        while self.order.len() > SENT_KEPT {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
    }

    /// What `sealed` said, if this member sealed it; it is not kept any longer.
    pub fn take(&mut self, sealed: &[u8]) -> Option<SealedBody> {
        let body = self.map.remove(sealed)?;
        self.order.retain(|s| s.as_slice() != sealed);
        Some(body)
    }
}

/// An opened message's text and embeds.
pub type Opened = (String, Vec<Embed>);

impl State {
    /// Seals `body` for channel `ch` of `community`, keeping it for its echo.
    ///
    /// # Errors
    /// [`E2eeError`]; `None` when the community's groups are not loaded.
    pub fn seal(
        &mut self,
        community: CommunityId,
        ch: ChannelId,
        body: &SealedBody,
    ) -> Option<Result<Opaque, E2eeError>> {
        let sealed = self.groups.get(&community)?.seal(ch, body);
        if let Ok(s) = &sealed {
            self.sent.keep(&s.0, body.clone());
        }
        Some(sealed)
    }

    /// Opens sealed message `message` of channel `ch` and keeps its plaintext. This member's
    /// own reads from what it sealed; one whose key was used already, from what was read
    /// before. `None`: it does not open here (sent before this member was added);
    /// `Some(Err)`: it names another author than the host says.
    pub fn open(
        &mut self,
        community: CommunityId,
        ch: ChannelId,
        message: MessageId,
        author: MemberId,
        sealed: &[u8],
    ) -> Option<Result<Opened, String>> {
        let g = self.groups.get(&community)?;
        let me = g.me();
        let body = match g.open(ch, sealed) {
            Ok((sender, body)) if sender == author => body,
            Ok(_) => return Some(Err("the sealed author is not the message's author".into())),
            // Checked first: an edit's echo must not read the text the message had before.
            Err(_)
                if author == me
                    && let Some(body) = self.sent.take(sealed) =>
            {
                body
            }
            Err(_) => {
                let b = self.plain.get(&community)?.get(&message)?;
                return Some(Ok((b.content.clone(), b.embeds.clone())));
            }
        };
        let out = (body.content.clone(), body.embeds.clone());
        self.plain.entry(community).or_default().keep(message, body);
        Some(Ok(out))
    }
}
