//! The outbox on the driver's side: posts stored per community in `outbox.json` before they
//! leave, read back after a restart, and published to the client handle (`Client::outbox`).

use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use zaun_community_protocol::client::Prepared;
use zaun_community_protocol::command::object::{Embed, Opaque};
use zaun_community_protocol::crypto::mls::{SEALED_BODY_V1, SealedBody};
use zaun_community_protocol::ids::{CommunityId, MemberId};

use super::run::Driver;
use crate::event::Event;
use crate::outbox::{OutboxEntry, OutboxState};

/// The private file of a community's outbox.
const FILE: &str = "outbox.json";

/// The outbox as the client handle reads it.
pub(crate) type Shared = Arc<Mutex<Vec<OutboxEntry>>>;

/// One post in the outbox, with what its outcome event needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Item {
    pub(crate) entry: OutboxEntry,
    pub(crate) author: MemberId,
    pub(crate) embeds: Vec<Embed>,
    /// The prepared envelope, sent as is until the host answers.
    pub(crate) text: String,
    /// Encrypted channels: the epoch `text` was sealed in; sealed again (a new envelope) when
    /// the group has moved on or the host refused it for its epoch.
    #[serde(default)]
    pub(crate) sealed_epoch: Option<u64>,
    /// Encrypted channels: what `text` carries sealed, so its echo reads after a restart too.
    #[serde(default)]
    pub(crate) sealed: Option<Opaque>,
}

impl Item {
    /// What this post says, as sealed.
    pub(crate) fn sealed_body(&self) -> SealedBody {
        SealedBody {
            v: SEALED_BODY_V1,
            content: self.entry.content.clone(),
            embeds: self.embeds.clone(),
            files: Vec::new(),
        }
    }

    /// Its prepared command, when the stored text still reads.
    pub(crate) fn prepared(&self) -> Option<Prepared> {
        Prepared::parse(&self.text)
    }
}

/// Every post on its way. Eviction: an item leaves when the host accepts it, or when the
/// application discards it (a failed one), or with its community.
#[derive(Debug, Default)]
pub(crate) struct Outbox {
    pub(crate) items: Vec<Item>,
}

impl Driver {
    /// Reads `community`'s stored outbox (after a restart); its posts go once it is ready.
    pub(crate) fn outbox_load(&mut self, community: CommunityId) {
        let Some(bytes) = self.store.get_private(&community, FILE) else {
            return;
        };
        match serde_json::from_slice::<Vec<Item>>(&bytes) {
            // A hold was for the session it was saved in: the next one learns its own.
            Ok(items) => {
                // A sealed post's echo reads from what it sealed (MLS never opens one's own).
                self.e2ee.with(|s| {
                    for i in &items {
                        if let Some(sealed) = &i.sealed {
                            s.sent.keep(&sealed.0, i.sealed_body());
                        }
                    }
                });
                self.outbox
                    .items
                    .extend(items.into_iter().map(|mut i: Item| {
                        if let OutboxState::Sending { hold, .. } = &mut i.entry.state {
                            *hold = None;
                        }
                        i
                    }));
            }
            Err(e) => self.emit(Event::Warning(format!("unreadable outbox: {e}"))),
        }
        self.outbox_publish();
    }

    /// Writes `community`'s outbox (removing the file once empty) and publishes the change.
    pub(crate) fn outbox_save(&mut self, community: CommunityId) {
        let items: Vec<&Item> = self
            .outbox
            .items
            .iter()
            .filter(|i| i.entry.community == community)
            .collect();
        let written = if items.is_empty() {
            self.store.delete_private(&community, FILE)
        } else {
            serde_json::to_vec(&items)
                .map_err(|e| crate::error::Error::Store(e.to_string()))
                .and_then(|bytes| self.store.put_private(&community, FILE, &bytes))
        };
        if let Err(e) = written {
            self.emit(Event::Warning(format!("outbox not saved: {e}")));
        }
        self.outbox_publish();
    }

    pub(crate) fn outbox_publish(&self) {
        let view = self.outbox.items.iter().map(|i| i.entry.clone()).collect();
        *self
            .outbox_view
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = view;
    }

    /// The item for `pending`.
    pub(crate) fn outbox_item(&mut self, pending: u64) -> Option<&mut Item> {
        self.outbox
            .items
            .iter_mut()
            .find(|i| i.entry.pending == pending)
    }

    /// Marks `pending` failed for good with `error`, saves, and tells the application.
    pub(crate) fn outbox_fail(&mut self, pending: u64, error: String) {
        let Some(item) = self.outbox_item(pending) else {
            return;
        };
        item.entry.state = OutboxState::Failed {
            error: error.clone(),
        };
        let (community, channel) = (item.entry.community, item.entry.channel);
        self.outbox_save(community);
        self.emit(Event::SendFailed {
            pending,
            community,
            channel,
            error,
        });
    }

    /// The outbox post request `id` on connection `friend` is, leaving its waiter.
    pub(crate) fn outbox_waiter(
        &mut self,
        friend: i64,
        id: &zaun_community_protocol::ids::RequestId,
    ) -> Option<u64> {
        let pending = self.outbox_pending(friend, id)?;
        self.links.get_mut(&friend)?.waiters.remove(id);
        Some(pending)
    }

    /// The outbox post request `id` on connection `friend` is, if any.
    pub(crate) fn outbox_pending(
        &self,
        friend: i64,
        id: &zaun_community_protocol::ids::RequestId,
    ) -> Option<u64> {
        if let super::state::Waiter::Outbox(pending) = self.links.get(&friend)?.waiters.get(id)? {
            Some(*pending)
        } else {
            None
        }
    }

    /// `community` is forgotten here: its posts go with it, unsaved (its directory goes too).
    pub(crate) fn outbox_forget(&mut self, community: CommunityId) {
        self.outbox.items.retain(|i| i.entry.community != community);
        self.outbox_publish();
    }

    /// `community`'s connection closed: its posts on their way cannot go.
    pub(crate) fn outbox_closed(&mut self, community: CommunityId) {
        let sending: Vec<u64> = self
            .outbox
            .items
            .iter()
            .filter(|i| i.entry.community == community)
            .filter(|i| matches!(i.entry.state, OutboxState::Sending { .. }))
            .map(|i| i.entry.pending)
            .collect();
        for pending in sending {
            self.outbox_fail(pending, "the host closed the connection".into());
        }
    }
}
