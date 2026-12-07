//! Sending the outbox: a post is stored, then sent as soon as its community's session is
//! ready (at once, after a reconnect's welcome, or after a restart), each time with its own
//! `request_id` and bytes; its answer settles it.

use zaun_community_protocol::client::{Prepared, Response, SessionState};
use zaun_community_protocol::command::message;
use zaun_community_protocol::envelope::ErrorBody;

use super::outbox::Item;
use super::run::Driver;
use super::state::{PendingPost, Waiter};
use crate::error::{Error, Result};
use crate::event::{Event, Message};
use crate::outbox::{OutboxEntry, OutboxState};

impl Driver {
    /// Stores a new post, then sends it if its community is ready.
    pub(crate) fn outbox_add(&mut self, prepared: &Prepared, post: PendingPost, created: u64) {
        let Some(community) = prepared.community else {
            return;
        };
        let entry = OutboxEntry {
            pending: post.pending,
            community,
            channel: post.channel,
            content: post.content,
            created_at: created,
            state: OutboxState::Sending {
                retry_at: None,
                error: None,
            },
        };
        self.outbox.items.push(Item {
            entry,
            author: post.author,
            embeds: post.embeds,
            reply_to: post.reply_to,
            mentions: post.mentions,
            text: prepared.text.to_string(),
        });
        self.outbox_save(community);
        self.outbox_flush();
    }

    /// Sends every post on its way whose community's session is ready and does not hold it
    /// already, oldest first (a session resends what it holds itself).
    pub(crate) fn outbox_flush(&mut self) {
        let now = self.now();
        for i in 0..self.outbox.items.len() {
            let item = &self.outbox.items[i];
            if !matches!(item.entry.state, OutboxState::Sending { .. }) {
                continue;
            }
            let (pending, community, created) = (
                item.entry.pending,
                item.entry.community,
                item.entry.created_at,
            );
            let Some(prepared) = item.prepared() else {
                continue;
            };
            let Some(link) = self
                .links
                .values_mut()
                .find(|l| l.community == Some(community))
            else {
                continue;
            };
            let id = prepared.request_id;
            if *link.session.state() != SessionState::Ready || link.session.is_pending(&id) {
                continue;
            }
            if link.session.send_prepared(&prepared, created, now).is_ok() {
                link.waiters.insert(id, Waiter::Outbox(pending));
            }
        }
    }

    /// The host answered post `pending`: accepted (it leaves the outbox and the application
    /// hears [`Event::Sent`]) or refused for good (it stays, failed).
    pub(crate) fn outbox_answered(&mut self, pending: u64, r: &Response) {
        let decoded = r.decode::<message::Send>();
        let Some(i) = self
            .outbox
            .items
            .iter()
            .position(|i| i.entry.pending == pending)
        else {
            return;
        };
        let sent = match decoded {
            Ok(sent) => sent,
            Err(e) => {
                return self.outbox_fail(
                    pending,
                    crate::error::refused("message.send", e).to_string(),
                );
            }
        };
        let item = self.outbox.items.remove(i);
        let community = item.entry.community;
        self.outbox_save(community);
        let is_dm = crate::dm::in_dm(&self.cache, community, item.entry.channel);
        self.emit(Event::Sent {
            pending,
            message: Message {
                community,
                channel: item.entry.channel,
                sequence: sent.sequence,
                id: sent.message_id,
                author: item.author,
                content: item.entry.content,
                embeds: item.embeds,
                components: Vec::new(),
                flags: 0,
                interaction: None,
                reply_to: item.reply_to,
                mentions: item.mentions,
                attachments: Vec::new(),
                timestamp: sent.timestamp,
                is_dm,
            },
        });
    }

    /// The host refused post `pending` for now: the session sends it again at `retry_at`.
    pub(crate) fn outbox_retrying(&mut self, pending: u64, error: &ErrorBody, retry_at: u64) {
        let Some(item) = self.outbox_item(pending) else {
            return;
        };
        item.entry.state = OutboxState::Sending {
            retry_at: Some(retry_at),
            error: serde_json::to_value(error.code)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned)),
        };
        let community = item.entry.community;
        self.outbox_save(community);
    }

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
