//! Host events into the cache and out to the application; snapshot pages; saving cursors.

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
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            c.apply(&event);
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
            self.emit(Event::Ready(community));
        }
    }

    /// Writes one link's `state.json`.
    pub(crate) fn save(&mut self, friend: i64) {
        let channels: Vec<_> = {
            let Some(c) = self.links.get(&friend).and_then(|l| l.community) else {
                return;
            };
            self.cache
                .lock()
                .ok()
                .and_then(|cache| cache.get(&c).map(|c| c.channels.keys().copied().collect()))
                .unwrap_or_default()
        };
        let me = self.links.get(&friend).and_then(|l| {
            let c = l.community?;
            let member = self.cache.lock().ok()?.get(&c).map(|c| c.me)?;
            Some(Saved {
                community_id: c,
                host_id: l.session.welcome().map(|w| w.host_id)?,
                friend,
                member_id: member,
                member_seq: l.session.cursors().member(),
                channel_seqs: l.channel_seqs(&channels),
                accepted: l.accepted.as_ref().map(SavedAccepted::from),
                moving: self.moves.get(&c).map(super::moves::Move::saved),
            })
        });
        if let Some(saved) = me {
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
}
