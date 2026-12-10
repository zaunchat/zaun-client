//! The outbox under rate limits: a post held back says by what and until when (its state's
//! `hold`), and its mentions are charged as the host counts them.

use super::run::Driver;
use crate::outbox::OutboxState;
use crate::rate::RateHold;

impl Driver {
    /// Post `pending` is held back by `hold` (or no longer, with `None`). A hold lasts a
    /// session, so it is published but not written to `outbox.json`.
    pub(crate) fn outbox_hold(&mut self, pending: u64, hold: Option<RateHold>) {
        let Some(item) = self.outbox_item(pending) else {
            return;
        };
        let OutboxState::Sending { hold: now, .. } = &mut item.entry.state else {
            return;
        };
        if *now == hold {
            return;
        }
        *now = hold;
        self.outbox_publish();
    }

    /// Takes the holds that passed at `now` off the outbox's posts.
    pub(crate) fn outbox_unhold(&mut self, now: u64) {
        let mut changed = false;
        for item in &mut self.outbox.items {
            if let OutboxState::Sending { hold, .. } = &mut item.entry.state
                && hold.as_ref().is_some_and(|h| h.until <= now)
            {
                *hold = None;
                changed = true;
            }
        }
        if changed {
            self.outbox_publish();
        }
    }
}
