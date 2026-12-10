//! The application's say over a failed post of the outbox: send it again, as a new post, or
//! drop it.

use super::run::Driver;
use crate::error::{Error, Result};
use crate::outbox::OutboxState;

impl Driver {
    /// The application retries failed post `pending`: as a new post (a new `request_id`; the
    /// host refused the old one for good, or forgot it).
    pub(crate) fn outbox_retry(&mut self, pending: u64) -> Result<()> {
        let item = self
            .outbox_item(pending)
            .ok_or_else(|| Error::Protocol("no such pending post".into()))?;
        if !matches!(item.entry.state, OutboxState::Failed { .. }) {
            return Err(Error::Protocol("the post is still on its way".into()));
        }
        let renewed = item
            .prepared()
            .and_then(|p| p.renewed().ok())
            .ok_or_else(|| Error::Protocol("the stored post does not read".into()))?;
        item.text = renewed.text.to_string();
        item.entry.state = OutboxState::Sending {
            retry_at: None,
            error: None,
            hold: None,
        };
        let community = item.entry.community;
        self.outbox_save(community);
        self.outbox_flush();
        Ok(())
    }

    /// The application drops failed post `pending`.
    pub(crate) fn outbox_discard(&mut self, pending: u64) -> Result<()> {
        let i = self
            .outbox
            .items
            .iter()
            .position(|i| i.entry.pending == pending)
            .ok_or_else(|| Error::Protocol("no such pending post".into()))?;
        if !matches!(self.outbox.items[i].entry.state, OutboxState::Failed { .. }) {
            return Err(Error::Protocol("the post is still on its way".into()));
        }
        let item = self.outbox.items.remove(i);
        self.outbox_save(item.entry.community);
        Ok(())
    }
}
