//! Sending the outbox: a post is stored, then sent as soon as its community's session is
//! ready (at once, after a reconnect's welcome, or after a restart), each time with its own
//! `request_id` and bytes; its answer settles it.

use zaun_community_protocol::client::{Prepared, Response, SessionState};
use zaun_community_protocol::command::{Body, message};
use zaun_community_protocol::envelope::ErrorBody;

use super::outbox::Item;
use super::rate_wait::Going;
use super::run::Driver;
use super::state::{PendingPost, Waiter};
use crate::event::{Event, Message};
use crate::limits::kind::Lane;
use crate::outbox::{OutboxEntry, OutboxState};

impl Driver {
    /// Stores a new post, then sends it if its community is ready.
    pub(crate) fn outbox_add(&mut self, prepared: &Prepared, post: PendingPost, created: u64) {
        let Some(community) = prepared.community else {
            return;
        };
        let post_channel = post.channel;
        let entry = OutboxEntry {
            pending: post.pending,
            community,
            channel: post.channel,
            content: post.content,
            reply_to: post.reply_to,
            mentions: post.mentions,
            stickers: post.stickers,
            created_at: created,
            state: OutboxState::Sending {
                retry_at: None,
                error: None,
                hold: None,
            },
        };
        self.outbox.items.push(Item {
            entry,
            author: post.author,
            embeds: post.embeds,
            text: prepared.text.to_string(),
            sealed_epoch: None,
            sealed: None,
        });
        self.outbox_save(community);
        // The host ends this member's typing with the post; the next start goes at once.
        let _ = self.typing_out.stop(post_channel, created);
        self.outbox_flush();
    }

    /// Sends every post on its way whose community's session is ready and does not hold it
    /// already, oldest first (a session resends what it holds itself). A post a rate limit,
    /// slowmode or this client's pacing holds back waits, its `hold` saying until when.
    pub(crate) fn outbox_flush(&mut self) {
        let now = self.now();
        for i in 0..self.outbox.items.len() {
            // Encrypted channels: sealed for the group's epoch now, or held until there is one.
            if !self.outbox_seal(i) {
                continue;
            }
            let item = &self.outbox.items[i];
            if !matches!(item.entry.state, OutboxState::Sending { .. }) {
                continue;
            }
            let e = &item.entry;
            let (pending, community, channel, created) =
                (e.pending, e.community, e.channel, e.created_at);
            let mentions = crate::limits::kind::mention_cost(&e.mentions);
            let Some(prepared) = item.prepared() else {
                continue;
            };
            let id = prepared.request_id;
            let Some(link) = self.links.values().find(|l| l.community == Some(community)) else {
                continue;
            };
            if *link.session.state() != SessionState::Ready || link.session.is_pending(&id) {
                continue;
            }
            let mut g = Going::new(community, Some(channel), message::Send::NAME, Lane::User);
            g.pending = Some(pending);
            g.mentions = mentions;
            if let Some(h) = self.rate_wait(&g, now) {
                self.outbox_hold(pending, Some(h));
                continue;
            }
            let Some(link) = self
                .links
                .values_mut()
                .find(|l| l.community == Some(community))
            else {
                continue;
            };
            if link.session.send_prepared(&prepared, created, now).is_ok() {
                link.waiters.insert(id, Waiter::Outbox(pending));
                self.rate.channels.insert(id, channel);
                if let Some(p) = self.rate.pacers.get_mut(&community) {
                    p.take(g.cost(), now);
                }
                self.outbox_hold(pending, None);
            }
        }
    }

    /// The host answered post `pending`: accepted (it leaves the outbox and the application
    /// hears [`Event::Sent`]) or refused for good (it stays, failed).
    pub(crate) fn outbox_answered(&mut self, pending: u64, r: &Response) {
        // Encrypted channels: sealed in an epoch the group has left, or a removal comes first.
        // It is sealed again for the next epoch and sent again.
        if let Err(e) = &r.result
            && Self::reseal(e.code)
            && let Some(item) = self.outbox_item(pending)
        {
            item.sealed_epoch = None;
            let community = item.entry.community;
            self.outbox_save(community);
            return;
        }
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
        // A sealed post reads in the history by its id, echo or not.
        if item.sealed.is_some() && self.e2ee_load(community) {
            self.e2ee.with(|s| {
                s.plain
                    .entry(community)
                    .or_default()
                    .keep(sent.message_id, item.sealed_body());
            });
            self.e2ee_save(community);
        }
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
                reply_to: item.entry.reply_to,
                mentions: item.entry.mentions,
                attachments: Vec::new(),
                stickers: item.entry.stickers,
                kind: zaun_community_protocol::command::object::MessageKind::Default,
                reference: None,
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
        let hold = match &mut item.entry.state {
            OutboxState::Sending { hold, .. } => hold.take(),
            OutboxState::Failed { .. } => None,
        };
        item.entry.state = OutboxState::Sending {
            retry_at: Some(retry_at),
            error: serde_json::to_value(error.code)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned)),
            hold,
        };
        let community = item.entry.community;
        self.outbox_save(community);
    }
}
