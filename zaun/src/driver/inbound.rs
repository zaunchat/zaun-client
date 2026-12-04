//! Host events into the cache and out to the application; snapshot pages; saving cursors.

use std::sync::PoisonError;

use zaun_community_protocol::client::{ReceivedEvent, Response};
use zaun_community_protocol::command::sync::{self, SnapshotPart};
use zaun_community_protocol::event::Event as Catalogue;

use super::answers::request_part;
use super::run::Driver;
use crate::event::{Event, Message};
use crate::store::{Saved, SavedAccepted};

impl Driver {
    pub(crate) fn on_event(&mut self, friend: i64, received: ReceivedEvent) {
        let ReceivedEvent { envelope, event } = received;
        let community = envelope.community_id;
        if let Some(link) = self.links.get_mut(&friend) {
            link.dirty = true;
        }
        if let Catalogue::MemberRemoved(removed) = &event {
            self.links.remove(&friend);
            let _ = self.sx.remove_friend(friend);
            if let Ok(mut cache) = self.cache.lock() {
                cache.remove(&community);
            }
            let _ = self.store.remove(&community);
            self.pins
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&community);
            crate::voice::end(&self.voice, community);
            return self.emit(Event::Removed {
                community,
                reason: removed.reason,
            });
        }
        if let Catalogue::DescriptorUpdated(d) = &event {
            self.descriptor_updated(friend, community, d);
        }
        if let Catalogue::AttachmentUpdated(a) = &event {
            self.upload_settled(a);
        }
        let now = self.now();
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            c.apply(&event);
            // typing: who is typing, per channel (named or anonymous, §10.5).
            if let Catalogue::SignalTyping(t) = &event {
                c.saw_typing(t, now);
            }
        }
        if crate::voice::route(&self.voice, community, &event) {
            return;
        }
        let out = match (event, envelope.channel_id, envelope.sequence) {
            (Catalogue::MessageCreated(m), Some(channel), Some(sequence)) => {
                Event::Message(Message {
                    community,
                    channel,
                    sequence,
                    id: m.message_id,
                    author: m.author_id,
                    content: m.content,
                    embeds: m.embeds,
                    reply_to: m.reply_to,
                    attachments: m.attachments,
                    timestamp: envelope.timestamp,
                })
            }
            (event, channel, _) => Event::Update {
                community,
                channel,
                actor: envelope.actor_id,
                event: Box::new(event),
            },
        };
        self.emit(out);
    }

    pub(crate) fn snapshot_page(&mut self, friend: i64, part: SnapshotPart, r: &Response) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            // A part asked for behind the redeem was answered before the binding (the redeem
            // failed or is being resent): the binding asks again.
            link.early_snapshot = false;
            link.loading = 0;
            return;
        };
        let Ok(page) = r.decode::<sync::Snapshot>() else {
            link.loading = link.loading.saturating_sub(1);
            return self.emit(Event::Warning(format!("the {part:?} snapshot was refused")));
        };
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            for item in page.items {
                c.absorb(item);
            }
        }
        if let Some(next) = page.next
            && request_part(link, community, part, Some(next), now)
        {
            return;
        }
        link.loading = link.loading.saturating_sub(1);
        if link.loading == 0 {
            if let Ok(mut cache) = self.cache.lock()
                && let Some(c) = cache.get_mut(&community)
            {
                c.loaded = true;
            }
            self.emit(Event::Ready(community));
        }
    }

    /// Writes one link's `state.json`.
    pub(crate) fn save(&mut self, friend: i64) {
        if let Some(saved) = self.saved(friend) {
            match self.store.save(&saved) {
                Ok(()) => {
                    if let Some(link) = self.links.get_mut(&friend) {
                        link.dirty = false;
                    }
                }
                Err(e) => self.emit(Event::Warning(e.to_string())),
            }
        }
    }

    /// What one link's `state.json` holds now; `None` before its community and host are known.
    pub(crate) fn saved(&self, friend: i64) -> Option<Saved> {
        let l = self.links.get(&friend)?;
        let c = l.community?;
        let (member, channels): (_, Vec<_>) = {
            let cache = self.cache.lock().ok()?;
            let community = cache.get(&c)?;
            (community.me, community.channels.keys().copied().collect())
        };
        let pins = self
            .pins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&c)
            .cloned()
            .unwrap_or_default();
        Some(Saved {
            community_id: c,
            host_id: l.session.welcome().map(|w| w.host_id)?,
            friend,
            member_id: member,
            member_seq: l.session.cursors().member(),
            channel_seqs: l.channel_seqs(&channels),
            accepted: l.accepted.as_ref().map(SavedAccepted::from),
            moving: self.moves.get(&c).map(super::moves::Move::saved),
            pins,
        })
    }
}
