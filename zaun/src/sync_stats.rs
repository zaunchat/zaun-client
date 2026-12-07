//! Counts of the sync traffic this client made, so it can be measured (`Client::sync_stats`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use zaun_community_protocol::client::SessionStats;

/// What this client sent and received on its community connections since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncStats {
    /// SimpleX messages handed to SimpleX: one per flush of a connection's frames (§5.4).
    pub messages_out: u64,
    /// Frames sent (each fragment counts).
    pub frames_out: u64,
    /// Frames received (each fragment counts).
    pub frames_in: u64,
    /// Commands sent again with the same `request_id`, by the sessions open now.
    pub resends: u64,
    /// `sync.ack` requests, by the sessions open now.
    pub acks: u64,
    /// `sync.resume` and catch-up `sync.events` requests, by the sessions open now.
    pub resumes: u64,
    /// Stream gaps seen, by the sessions open now.
    pub gaps: u64,
}

/// The counters, shared by the driver (writes) and the client handle (reads).
#[derive(Debug, Default)]
pub(crate) struct Counters {
    messages_out: AtomicU64,
    frames_out: AtomicU64,
    frames_in: AtomicU64,
    resends: AtomicU64,
    acks: AtomicU64,
    resumes: AtomicU64,
    gaps: AtomicU64,
}

/// The driver's handle on the counters.
pub(crate) type Shared = Arc<Counters>;

impl Counters {
    /// One flush of `frames` frames on a connection.
    pub(crate) fn sent(&self, frames: usize) {
        self.messages_out.fetch_add(1, Ordering::Relaxed);
        let frames = u64::try_from(frames).unwrap_or(u64::MAX);
        self.frames_out.fetch_add(frames, Ordering::Relaxed);
    }

    /// One frame received.
    pub(crate) fn received(&self) {
        self.frames_in.fetch_add(1, Ordering::Relaxed);
    }

    /// The sum of the open sessions' own counts.
    pub(crate) fn sessions(&self, total: SessionStats) {
        self.resends.store(total.resends, Ordering::Relaxed);
        self.acks.store(total.acks, Ordering::Relaxed);
        self.resumes.store(total.resumes, Ordering::Relaxed);
        self.gaps.store(total.gaps, Ordering::Relaxed);
    }

    /// A copy of the counts now.
    pub(crate) fn snapshot(&self) -> SyncStats {
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        SyncStats {
            messages_out: get(&self.messages_out),
            frames_out: get(&self.frames_out),
            frames_in: get(&self.frames_in),
            resends: get(&self.resends),
            acks: get(&self.acks),
            resumes: get(&self.resumes),
            gaps: get(&self.gaps),
        }
    }
}

/// Adds one session's counts to `total`.
pub(crate) const fn add(total: SessionStats, s: SessionStats) -> SessionStats {
    SessionStats {
        resends: total.resends.saturating_add(s.resends),
        acks: total.acks.saturating_add(s.acks),
        resumes: total.resumes.saturating_add(s.resumes),
        gaps: total.gaps.saturating_add(s.gaps),
    }
}
