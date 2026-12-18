//! Host events into the cache and out to the application; snapshot pages; saving cursors.

use std::sync::PoisonError;

use zaun_community_protocol::client::{ReceivedEvent, Response};
use zaun_community_protocol::command::sync::{self, SnapshotPart};
use zaun_community_protocol::envelope::Stream as WireStream;
use zaun_community_protocol::event::{Event as Catalogue, PresenceSignals};
use zaun_community_protocol::ids::ChannelId;

use super::answers::request_part;
use super::run::Driver;
use crate::event::{Event, Message};
use crate::store::{Saved, SavedAccepted};

impl Driver {
    pub(crate) fn on_event(&mut self, friend: i64, mut received: ReceivedEvent) {
        // Encrypted channels: groups move along, sealed messages open in place.
        self.e2ee_inbound(friend, &mut received);
        let ReceivedEvent { envelope, event } = received;
        let community = envelope.community_id;
        if let Some(link) = self.links.get_mut(&friend) {
            link.dirty = true;
        }
        if let Catalogue::MemberRemoved(removed) = &event {
            return self.removed(community, removed.reason);
        }
        if let Catalogue::DescriptorUpdated(d) = &event {
            self.descriptor_updated(friend, community, d);
        }
        if let Catalogue::AttachmentUpdated(a) = &event {
            self.upload_settled(a);
        }
        match &event {
            Catalogue::DmRequestCreated(r) => self.dm_request_created(community, r),
            Catalogue::DmRequestAccepted(a) => self.dm_request_accepted(community, a),
            Catalogue::DmRequestClosed(c) => self.dm_request_closed(community, c),
            _ => {}
        }
        let now = self.now();
        // DM: `dm.created` for a DM the cache did not know, and `dm.closed`, become events.
        let mut dm_event = None;
        let mut stale = false;
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            dm_event = match &event {
                Catalogue::DmCreated(ch) => crate::dm::DmChannel::from_channel(ch)
                    .filter(|dm| !c.dms.contains_key(&dm.channel_id))
                    .map(|dm| Event::DmCreated { community, dm }),
                Catalogue::DmClosed(d) => {
                    c.dms
                        .contains_key(&d.channel_id)
                        .then_some(Event::DmClosed {
                            community,
                            channel: d.channel_id,
                        })
                }
                _ => None,
            };
            c.apply(&event);
            // typing: who is typing, per channel (named or anonymous, §10.5).
            if let Catalogue::SignalTyping(t) = &event {
                stale = !c.saw_typing(t, now);
            }
            // typing: a post ends its author's typing (the host's next list says so too).
            if let (Catalogue::MessageCreated(m), Some(ch)) = (&event, envelope.channel_id) {
                c.posted(ch, m.author_id);
            }
            // presence: who is online, and doing what (§10.5).
            if let Catalogue::SignalPresence(p) = &event {
                c.saw_presence(p);
            }
        }
        if matches!(
            event,
            Catalogue::ExpressionCreated(_)
                | Catalogue::ExpressionUpdated(_)
                | Catalogue::ExpressionDeleted(_)
        ) {
            self.save_expressions(community);
        }
        // typing: a list older than the one shown says nothing.
        if stale {
            return;
        }
        // Unread: the event's channel, or the channels a digest names.
        let touched: Vec<ChannelId> = match &event {
            Catalogue::ChannelActivity(a) => a.channels.iter().map(|e| e.channel_id).collect(),
            _ => envelope.channel_id.into_iter().collect(),
        };
        self.note_unread(friend, community, touched);
        if let Some(e) = dm_event {
            return self.emit(e);
        }
        if let (Some(channel), Some(seq), WireStream::Channel) =
            (envelope.channel_id, envelope.sequence, envelope.stream)
            && self.reported_early(friend, channel, seq)
        {
            return;
        }
        if crate::voice::route(&self.voice, community, &event) {
            return;
        }
        // DM: a message on a channel outside the visible ones is in a direct message.
        let (is_dm, new_dm) = match (&event, envelope.channel_id) {
            (Catalogue::MessageCreated(m), Some(channel)) => self
                .cache
                .lock()
                .ok()
                .and_then(|mut cache| {
                    let c = cache.get_mut(&community)?;
                    Some(crate::dm::observe(c, channel, m.author_id))
                })
                .unwrap_or((false, None)),
            _ => (false, None),
        };
        if let Some(dm) = new_dm {
            self.emit(Event::DmCreated { community, dm });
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
                    components: m.components,
                    flags: m.flags,
                    interaction: m.interaction_metadata.map(|b| *b),
                    reply_to: m.reply_to,
                    mentions: m.mentions,
                    attachments: m.attachments,
                    stickers: m.sticker_ids,
                    kind: m.kind,
                    reference: m.reference,
                    timestamp: envelope.timestamp,
                    is_dm,
                })
            }
            // One update per member: a list is the host's batching, not one change.
            (Catalogue::SignalPresence(list), channel, _) => {
                for p in list.presences {
                    self.emit(Event::Update {
                        community,
                        channel,
                        actor: envelope.actor_id,
                        event: Box::new(Catalogue::SignalPresence(PresenceSignals {
                            presences: vec![p],
                        })),
                    });
                }
                return;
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
            if link.unbound {
                // Asked for behind the hello; the host no longer binds this member.
                return;
            }
            return self.emit(Event::Warning(format!("the {part:?} snapshot was refused")));
        };
        link.resync.page(&page);
        let mut found = Vec::new();
        let mut catalogue = false;
        if let Ok(mut cache) = self.cache.lock()
            && let Some(c) = cache.get_mut(&community)
        {
            // Custom emoji and stickers (§8.16): the page as a whole, by revision.
            catalogue = part == SnapshotPart::Expressions && c.expressions_page(&page);
            // DM: open DMs come as channel items of kind `dm`.
            found.extend(page.items.into_iter().filter_map(|item| c.absorb(item)));
        }
        let more = match page.next {
            Some(next) => request_part(link, community, part, Some(next), now),
            None => false,
        };
        if !more {
            link.loading = link.loading.saturating_sub(1);
        }
        let ready = !more && link.loading == 0;
        if catalogue {
            self.save_expressions(community);
        }
        for dm in found {
            self.emit(Event::DmCreated { community, dm });
        }
        if ready {
            if let Ok(mut cache) = self.cache.lock()
                && let Some(c) = cache.get_mut(&community)
            {
                c.loaded = true;
            }
            self.emit(Event::Ready(community));
            self.e2ee_ready(friend);
            self.resynced(friend);
            self.request_apps(friend);
            self.request_presences(friend);
            self.viewing_out.reconnected(community);
            let now = self.now();
            self.flush_viewing(now);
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
            // DM: direct messages keep their cursors like channels.
            let ids = community.channels.keys().chain(community.dms.keys());
            (community.me, ids.copied().collect())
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
            address: l.address.clone(),
            friend,
            member_id: member,
            member_seq: l.session.cursors().member(),
            channel_seqs: l.channel_seqs(&channels),
            incarnation: l.session.incarnation(),
            accepted: l.accepted.as_ref().map(SavedAccepted::from),
            moving: self.moves.get(&c).map(super::moves::Move::saved),
            pins,
        })
    }
}
