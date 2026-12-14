//! Tiered push on the driver's side (specification §10.5): unread counts from the session's
//! cursors, and an early event reported once. A host pushes a channel's events in full only
//! while this client views it; otherwise it sends `channel.activity` digests with the
//! channel's head, and the events that mention the member at once, ahead of the cursor. The
//! session reads the channel from its cursor once it is viewed, so such an event comes again,
//! in order: the cache takes it again (events are upserts), but the application hears it once.

use std::collections::{BTreeMap, BTreeSet};

use zaun_community_protocol::ids::{ChannelId, CommunityId};

use super::run::Driver;

/// Early events remembered per channel at most; past it the oldest is forgotten (and its
/// in-order copy reported again, as an upsert).
const EARLY_PER_CHANNEL: usize = 64;

/// Channel events reported ahead of their channel's cursor, by channel and sequence.
/// Eviction: an entry leaves when the cursor passes it, and at most [`EARLY_PER_CHANNEL`]
/// stay per channel; channels are those of the community.
#[derive(Debug, Default)]
pub(crate) struct Early(BTreeMap<ChannelId, BTreeSet<u64>>);

impl Early {
    /// Event `seq` of `channel` arrives while the cursor is at `cursor`: whether it was
    /// reported already (it came early and now comes again, in order). The session hands
    /// over a whole frame or page at once, so the cursor may already be past `seq`: what is
    /// forgotten is only what this event passed.
    pub(crate) fn seen(&mut self, channel: ChannelId, seq: u64, cursor: u64) -> bool {
        let set = self.0.entry(channel).or_default();
        let again = if seq > cursor {
            set.insert(seq);
            while set.len() > EARLY_PER_CHANNEL {
                set.pop_first();
            }
            false
        } else {
            let again = set.remove(&seq);
            set.retain(|s| *s > seq);
            again
        };
        if set.is_empty() {
            self.0.remove(&channel);
        }
        again
    }
}

impl Driver {
    /// Whether channel event `seq` of `channel` on connection `friend` was reported already.
    pub(crate) fn reported_early(&mut self, friend: i64, channel: ChannelId, seq: u64) -> bool {
        let Some(link) = self.links.get_mut(&friend) else {
            return false;
        };
        let cursor = link.session.cursors().channel(&channel).unwrap_or(0);
        link.early.seen(channel, seq, cursor)
    }

    /// Copies the session's unread counts (events the host reported above the cursor, and the
    /// posts and mentions among them it counted) of `channels` into the community's cache.
    pub(crate) fn note_unread(
        &self,
        friend: i64,
        community: CommunityId,
        channels: impl IntoIterator<Item = ChannelId>,
    ) {
        let Some(link) = self.links.get(&friend) else {
            return;
        };
        let cursors = link.session.cursors();
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        let Some(c) = cache.get_mut(&community) else {
            return;
        };
        for id in channels {
            let known = c.channels.contains_key(&id) || c.dms.contains_key(&id);
            let counts = [
                (&mut c.unread, cursors.unread(&id)),
                (&mut c.unread_posts, cursors.unread_posts(&id)),
                (&mut c.unread_mentions, cursors.unread_mentions(&id)),
            ];
            for (map, n) in counts {
                if n == 0 || !known {
                    map.remove(&id);
                } else {
                    map.insert(id, n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GENERAL: ChannelId = ChannelId::from_bytes([1; 16]);

    #[test]
    fn an_early_event_is_reported_once_when_it_comes_again_in_order() {
        let mut e = Early::default();
        // A mention at 12 while the cursor is at 7 (not viewed): reported.
        assert!(!e.seen(GENERAL, 12, 7));
        // Viewing reads 8..=12 from the cursor in one page: the cursor is at 12 before the
        // first of them is handled. 8 is new, 12 was reported.
        assert!(!e.seen(GENERAL, 8, 12));
        assert!(e.seen(GENERAL, 12, 12));
        assert!(e.0.is_empty(), "nothing kept once the cursor passed it");
        // In order from the start: nothing is ever held back.
        assert!(!e.seen(GENERAL, 13, 13));
    }

    #[test]
    fn early_events_kept_per_channel_are_bounded() {
        let mut e = Early::default();
        for seq in 0..200 {
            e.seen(GENERAL, 1_000 + seq, 1);
        }
        assert_eq!(e.0[&GENERAL].len(), EARLY_PER_CHANNEL);
    }
}
