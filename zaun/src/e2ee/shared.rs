//! The MLS state the driver and the client handle share: each community's [`Groups`], the
//! plaintext of the sealed messages this member opened, and what it sealed itself.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use zaun_community_protocol::command::message::HistoryPage;
use zaun_community_protocol::crypto::mls::SealedBody;
use zaun_community_protocol::ids::{CommunityId, MessageId};

use super::Groups;
use super::own::Sent;

/// How many opened messages a community keeps. MLS keys open a message once, so what is not
/// kept here shows as unreadable when the history is read again.
pub const PLAIN_KEPT: usize = 5_000;

/// The plaintext of opened messages, oldest first out.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Plain {
    map: HashMap<MessageId, SealedBody>,
    order: VecDeque<MessageId>,
}

impl Plain {
    /// Keeps `body` for message `id`.
    pub fn keep(&mut self, id: MessageId, body: SealedBody) {
        if self.map.insert(id, body).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > PLAIN_KEPT {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
    }

    /// What message `id` said, if this member opened it.
    #[must_use]
    pub fn get(&self, id: &MessageId) -> Option<&SealedBody> {
        self.map.get(id)
    }
}

/// Every community's MLS state, behind one lock.
#[derive(Debug, Default)]
pub struct State {
    /// Each community's groups, loaded when it is first needed.
    pub groups: HashMap<CommunityId, Groups>,
    /// Each community's opened messages.
    pub plain: HashMap<CommunityId, Plain>,
    /// What this member sealed, until its echo comes back.
    pub sent: Sent,
}

/// [`State`], shared.
#[derive(Debug, Clone, Default)]
pub struct Shared(Arc<Mutex<State>>);

impl Shared {
    /// Runs `f` with the state locked.
    pub fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Fills in the sealed messages of a history page with what this member read when they
    /// arrived (the host only has their ciphertext); one it never read (sent before it was
    /// added) keeps an empty `content`.
    pub fn open_history(&self, community: CommunityId, page: &mut HistoryPage) {
        self.with(|s| {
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
