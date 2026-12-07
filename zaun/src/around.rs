//! A window of a channel's history around one sequence (`message.history` with `before` and
//! `after`, specification §8.5, §10.6): the pages to ask for, without I/O, so the native client
//! and the WebAssembly one walk the same steps.

use serde::Serialize;
use zaun_community_protocol::command::message::{History, HistoryPage};
use zaun_community_protocol::command::object::Message;

/// Most messages one window holds (one `message.history` page's limit).
pub const AROUND_MAX: u32 = 100;
/// Most pages one window asks for: a page the host cut short at its byte budget is continued,
/// up to this.
const ASKS_MAX: u8 = 8;

/// Messages around a sequence, oldest first, and whether more exist on either side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryWindow<M> {
    /// The messages, oldest first; the one asked for among them when `found`.
    pub messages: Vec<M>,
    /// Older messages exist (`message.history` with `before` the first one's sequence).
    pub has_more_before: bool,
    /// Newer messages exist (`message.history` with `after` the last one's sequence).
    pub has_more_after: bool,
    /// The member's floor in the channel (§10.6): nothing at or below it can be read.
    pub floor: u64,
    /// The sequence asked for is in `messages` (not deleted, not below the floor, readable).
    pub found: bool,
}

impl<M> HistoryWindow<M> {
    /// The same window with each message turned into another type.
    pub fn map<N>(self, f: impl FnMut(M) -> N) -> HistoryWindow<N> {
        HistoryWindow {
            messages: self.messages.into_iter().map(f).collect(),
            has_more_before: self.has_more_before,
            has_more_after: self.has_more_after,
            floor: self.floor,
            found: self.found,
        }
    }
}

/// Which side the next page reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// At and below the target, newest first.
    Older,
    /// Above the target.
    Newer,
    /// More below, when the newer side ended short (the target is near the newest).
    TopUp,
    Done,
}

/// The walk for one window: half the messages at and below the target, the rest above it,
/// then older ones again when the channel ends above it. Eviction: bounded by `want`.
#[derive(Debug)]
pub(crate) struct Around {
    target: u64,
    want: usize,
    older: Vec<Message>,
    newer: Vec<Message>,
    has_before: bool,
    has_after: bool,
    floor: u64,
    side: Side,
    asks: u8,
}

impl Around {
    /// A window of about `limit` messages (2 to [`AROUND_MAX`]) around sequence `target`.
    pub(crate) fn new(target: u64, limit: u32) -> Self {
        Self {
            target,
            want: limit.clamp(2, AROUND_MAX) as usize,
            older: Vec::new(),
            newer: Vec::new(),
            has_before: false,
            has_after: false,
            floor: 0,
            side: Side::Older,
            asks: 0,
        }
    }

    fn total(&self) -> usize {
        self.older.len() + self.newer.len()
    }

    /// The next page to ask for, or `None` once the window is complete.
    pub(crate) fn next(&self) -> Option<History> {
        let room = |n: usize| u32::try_from(n.max(1)).unwrap_or(AROUND_MAX);
        let lowest = self.older.first().map(|m| m.sequence);
        match self.side {
            Side::Done => None,
            Side::Older => Some(History {
                before: Some(lowest.unwrap_or(self.target.saturating_add(1))),
                after: None,
                limit: room(self.want.div_ceil(2) - self.older.len()),
            }),
            Side::Newer => Some(History {
                before: None,
                after: Some(self.newer.last().map_or(self.target, |m| m.sequence)),
                limit: room(self.want - self.total()),
            }),
            Side::TopUp => Some(History {
                before: lowest,
                after: None,
                limit: room(self.want - self.total()),
            }),
        }
    }

    /// Takes the host's answer to the page [`next`](Self::next) asked for.
    pub(crate) fn take(&mut self, page: HistoryPage) {
        self.asks += 1;
        self.floor = page.floor;
        let got = !page.messages.is_empty();
        let more = page.has_more && got;
        match self.side {
            Side::Older | Side::TopUp => {
                let mut page = page.messages;
                page.retain(|m| !self.older.iter().any(|o| o.sequence == m.sequence));
                page.append(&mut self.older);
                self.older = page;
                self.has_before = more;
            }
            Side::Newer => {
                self.newer.extend(page.messages);
                self.has_after = more;
            }
            Side::Done => return,
        }
        self.side = self.after(self.side);
    }

    /// Where the walk goes after a page of `side`.
    fn after(&self, side: Side) -> Side {
        if self.asks >= ASKS_MAX || self.total() >= self.want {
            return Side::Done;
        }
        let top_up = self.has_before && !self.has_after && !self.older.is_empty();
        match side {
            Side::Older if self.has_before && self.older.len() < self.want.div_ceil(2) => {
                Side::Older
            }
            Side::Older => Side::Newer,
            Side::Newer if self.has_after => Side::Newer,
            Side::Newer | Side::TopUp if top_up => Side::TopUp,
            Side::Newer | Side::TopUp | Side::Done => Side::Done,
        }
    }

    /// The window, oldest first.
    pub(crate) fn finish(self) -> HistoryWindow<Message> {
        let found = self.older.iter().any(|m| m.sequence == self.target);
        let mut messages = self.older;
        messages.extend(self.newer);
        HistoryWindow {
            messages,
            has_more_before: self.has_before,
            has_more_after: self.has_after,
            floor: self.floor,
            found,
        }
    }
}
