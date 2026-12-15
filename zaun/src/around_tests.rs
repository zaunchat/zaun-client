//! The window around a sequence, against a stand-in for the host's `message.history`: its
//! exclusive bounds, the floor, the newest page below `before` or the oldest above `after`
//! (ascending either way), and a byte budget that cuts a page short with `has_more`.

use zaun_community_protocol::command::message::{History, HistoryPage};
use zaun_community_protocol::command::object::{Mentions, Message};
use zaun_community_protocol::ids::{ChannelId, MemberId, MessageId};

use crate::around::{Around, HistoryWindow};

/// A channel on the stand-in host: its live messages' sequences, the member's floor, and the
/// most messages a page's byte budget holds.
struct Host {
    live: Vec<u64>,
    floor: u64,
    budget: usize,
    asked: Vec<History>,
}

fn message(sequence: u64) -> Message {
    Message {
        message_id: MessageId::from_bytes([u8::try_from(sequence % 256).unwrap(); 16]),
        channel_id: ChannelId::from_bytes([1; 16]),
        sequence,
        author_id: MemberId::from_bytes([2; 16]),
        created_at: sequence,
        edited_at: None,
        content: format!("m{sequence}"),
        embeds: Vec::new(),
        components: Vec::new(),
        flags: 0,
        interaction_metadata: None,
        reply_to: None,
        mentions: Mentions::default(),
        attachments: Vec::new(),
        sticker_ids: Vec::new(),
        reactions: Vec::new(),
        kind: Default::default(),
        reference: None,
        pinned: false,
        sealed: None,
    }
}

impl Host {
    fn new(range: std::ops::RangeInclusive<u64>, floor: u64) -> Self {
        Self {
            live: range.collect(),
            floor,
            budget: usize::MAX,
            asked: Vec::new(),
        }
    }

    /// As zaun-host's `message.history` (engine `service/messages/history.rs`).
    fn history(&mut self, h: History) -> HistoryPage {
        assert!((1..=100).contains(&h.limit), "{h:?}");
        if let (Some(a), Some(b)) = (h.after, h.before) {
            assert!(a < b);
        }
        self.asked.push(h);
        let low = self.floor.max(h.after.unwrap_or(0));
        let high = h.before.unwrap_or(u64::MAX);
        let ascending = h.after.is_some();
        let mut range: Vec<u64> = self
            .live
            .iter()
            .copied()
            .filter(|s| low < *s && *s < high)
            .collect();
        if !ascending {
            range.reverse();
        }
        let limit = h.limit as usize;
        let mut has_more = range.len() > limit;
        range.truncate(limit);
        if range.len() > self.budget {
            range.truncate(self.budget);
            has_more = true;
        }
        if !ascending {
            range.reverse();
        }
        HistoryPage {
            messages: range.into_iter().map(message).collect(),
            has_more,
            floor: self.floor,
        }
    }

    fn around(&mut self, target: u64, limit: u32) -> HistoryWindow<u64> {
        let mut walk = Around::new(target, limit);
        while let Some(h) = walk.next() {
            let page = self.history(h);
            walk.take(page);
        }
        walk.finish().map(|m| m.sequence)
    }
}

fn seqs(r: std::ops::RangeInclusive<u64>) -> Vec<u64> {
    r.collect()
}

#[test]
fn a_window_in_the_middle_holds_the_target_and_more_on_both_sides() {
    let mut host = Host::new(1..=1000, 0);
    let w = host.around(500, 50);
    assert_eq!(w.messages, seqs(476..=525));
    assert!(w.found && w.has_more_before && w.has_more_after);
    assert_eq!(host.asked.len(), 2, "one page each way");
}

#[test]
fn near_the_channel_start_the_window_fills_from_above() {
    let mut host = Host::new(1..=1000, 0);
    let w = host.around(3, 50);
    assert_eq!(w.messages, seqs(1..=50));
    assert!(w.found && !w.has_more_before && w.has_more_after);
}

#[test]
fn near_the_newest_the_window_fills_from_below() {
    let mut host = Host::new(1..=1000, 0);
    let w = host.around(998, 50);
    assert_eq!(w.messages, seqs(951..=1000));
    assert!(w.found && w.has_more_before && !w.has_more_after);
    let newest = host.around(1000, 10);
    assert_eq!(newest.messages, seqs(991..=1000));
    assert!(newest.found && !newest.has_more_after);
}

#[test]
fn below_the_floor_the_window_starts_at_the_oldest_readable_message() {
    let mut host = Host::new(1..=1000, 400);
    let w = host.around(100, 20);
    assert_eq!(w.messages, seqs(401..=420));
    assert!(!w.found, "the target is below the floor");
    assert!(!w.has_more_before && w.has_more_after);
    assert_eq!(w.floor, 400);
    let at = host.around(400, 20);
    assert!(
        !at.found && at.messages.first() == Some(&401),
        "the floor itself is not readable"
    );
    let just_above = host.around(401, 20);
    assert!(just_above.found && !just_above.has_more_before);
}

#[test]
fn a_deleted_target_opens_between_its_neighbours() {
    let mut host = Host::new(1..=100, 0);
    host.live.retain(|s| *s != 50);
    let w = host.around(50, 10);
    assert!(!w.found);
    assert_eq!(w.messages, [45, 46, 47, 48, 49, 51, 52, 53, 54, 55]);
}

#[test]
fn pages_the_budget_cuts_short_are_continued_from_where_they_stopped() {
    let mut host = Host::new(1..=1000, 0);
    host.budget = 7;
    let w = host.around(500, 40);
    assert_eq!(w.messages, seqs(481..=520));
    assert!(w.found && w.has_more_before && w.has_more_after);
    assert!(host.asked.len() <= 8, "bounded: {}", host.asked.len());
}

#[test]
fn a_short_channel_is_read_whole_and_says_nothing_more() {
    let mut host = Host::new(1..=5, 0);
    let w = host.around(2, 50);
    assert_eq!(w.messages, seqs(1..=5));
    assert!(w.found && !w.has_more_before && !w.has_more_after);
    let mut none = Host::new(1..=1, 0);
    none.live.clear();
    let empty = none.around(1, 50);
    assert!(empty.messages.is_empty() && !empty.found);
    assert!(!empty.has_more_before && !empty.has_more_after);
}
