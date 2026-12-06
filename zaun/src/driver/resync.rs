//! `RESYNC_REQUIRED` (specification §10.2): a stream's cursor is older than the host keeps
//! (30 days, or the channel's retention; the member stream also 10 000 events). The session
//! only drops what it held, so the driver restarts the stream: a snapshot, then the member
//! cursor from its `as_of_member_seq` and a channel's from its `head_seq`, and a resume from
//! there. What a channel lost in between only `message.history` has, so the application hears
//! [`Event::ChannelResync`] and pages it again.

use std::collections::{BTreeMap, BTreeSet};

use zaun_community_protocol::client::CursorTable;
use zaun_community_protocol::command::object::Stream;
use zaun_community_protocol::command::sync::{SnapshotItem, SnapshotPage};
use zaun_community_protocol::ids::ChannelId;

use super::run::Driver;
use crate::event::Event;

/// The streams of one connection to restart.
#[derive(Debug, Default)]
pub(crate) struct Resync {
    /// Flagged while no snapshot for them was running; they start the next one. Eviction: they
    /// move to `armed` when it starts.
    waiting: Flags,
    /// Restarted when the running snapshot completes. Eviction: cleared then.
    armed: Flags,
    /// The smallest `as_of_member_seq` of the running snapshot's pages.
    as_of: Option<u64>,
    /// `head_seq` of the armed channels, from the running snapshot. Eviction: cleared at its end.
    heads: BTreeMap<ChannelId, u64>,
}

#[derive(Debug, Default)]
struct Flags {
    member: bool,
    /// Eviction: at most the community's channels; emptied as the flags move on.
    channels: BTreeSet<ChannelId>,
}

impl Flags {
    fn is_empty(&self) -> bool {
        !self.member && self.channels.is_empty()
    }
}

impl Resync {
    /// The host refused `stream`'s cursor; the next snapshot to start restarts it (a running
    /// one may have passed its channel already).
    pub(crate) fn flag(&mut self, stream: Stream, channel: Option<ChannelId>) {
        match (stream, channel) {
            (Stream::Member, _) => self.waiting.member = true,
            (Stream::Channel, Some(id)) => {
                self.waiting.channels.insert(id);
            }
            (Stream::Channel | Stream::Live, _) => {}
        }
    }

    /// A snapshot starts: the waiting flags are what it restarts.
    pub(crate) fn start(&mut self) {
        let waiting = std::mem::take(&mut self.waiting);
        self.armed.member |= waiting.member;
        self.armed.channels.extend(waiting.channels);
    }

    /// One snapshot page, before the cache takes its items.
    pub(crate) fn page(&mut self, page: &SnapshotPage) {
        if self.armed.is_empty() {
            return;
        }
        let low = self
            .as_of
            .map_or(page.as_of_member_seq, |a| a.min(page.as_of_member_seq));
        self.as_of = Some(low);
        for item in &page.items {
            if let SnapshotItem::Channel(c) = item
                && self.armed.channels.contains(&c.channel_id)
                && let Some(head) = c.head_seq
            {
                self.heads.insert(c.channel_id, head);
            }
        }
    }

    /// The snapshot completed: the armed streams restart from it (cursors only ever rise; a
    /// channel the snapshot no longer lists is not tracked). Returns the channels restarted
    /// and whether anything was, so the caller resumes.
    pub(crate) fn finish(&mut self, cursors: &mut CursorTable) -> (Vec<ChannelId>, bool) {
        let armed = std::mem::take(&mut self.armed);
        let heads = std::mem::take(&mut self.heads);
        let as_of = self.as_of.take();
        if armed.member
            && let Some(seq) = as_of.filter(|s| *s > cursors.member())
        {
            cursors.set_member(seq);
        }
        let mut channels = Vec::new();
        for id in armed.channels {
            match heads.get(&id) {
                Some(head) => {
                    if cursors.channel(&id).is_none_or(|c| c < *head) {
                        cursors.set_channel(id, *head);
                    }
                    channels.push(id);
                }
                None => cursors.remove_channel(&id),
            }
        }
        let any = armed.member || !channels.is_empty();
        (channels, any)
    }

    /// Flags still waiting for a snapshot of their own.
    pub(crate) fn pending(&self) -> bool {
        !self.waiting.is_empty()
    }
}

impl Driver {
    /// `ClientEvent::ResyncRequired`: restart the stream behind a snapshot.
    pub(crate) fn resync_required(
        &mut self,
        friend: i64,
        stream: Stream,
        channel: Option<ChannelId>,
    ) {
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        link.resync.flag(stream, channel);
        if link.loading == 0 {
            self.snapshot(friend);
        }
    }

    /// The snapshot completed: restart what it was for, tell the application which channels
    /// to page again, and start another for flags that came while it ran.
    pub(crate) fn resynced(&mut self, friend: i64) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        let (channels, any) = link.resync.finish(link.session.cursors_mut());
        if any {
            link.dirty = true;
            if link.session.resume_request(now).is_err() {
                self.emit(Event::Warning(
                    "could not resume after a resync; the next one will".into(),
                ));
            }
        }
        let again = self.links.get(&friend).is_some_and(|l| l.resync.pending());
        for channel in channels {
            self.emit(Event::ChannelResync { community, channel });
        }
        if again {
            self.snapshot(friend);
        }
    }
}
