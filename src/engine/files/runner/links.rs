//! Every connection the runner holds, and the idle ones kept between commands: the next chunk or file on a server skips the tunnel, TLS and XFTP handshakes, and the tunnel's count of new connections.
use super::link::FileLink;
use super::pace::Pace;
use crate::smp::{Dialer, PipeId, PipeInput};
use crate::xftp::{XftpError, XftpServer};

/// How long an idle connection is kept for another command.
const IDLE_MS: u64 = 30_000;
/// How long the runner keeps under what the tunnel took after it refused a connection.
const REFUSED_MS: u64 = 60_000;
/// Connections past which a job dials only for its first command; idle ones close first to
/// make room. The tunnel lets one address hold 8, and the relays need some of them.
pub(super) const BUDGET: usize = 4;
const _: () = assert!(
    super::work::CHUNKS_AT_ONCE <= BUDGET,
    "a download's chunks fit"
);

#[derive(Default)]
pub(super) struct Links {
    /// Ready connections with no command out, and since when. Eviction: after `IDLE_MS`, when
    /// they fail, and the oldest first when a dial needs room; never more than `BUDGET`.
    idle: Vec<(FileLink, u64)>,
    /// Connections held, idle or in use: dialled and not closed yet.
    open: usize,
    /// New tunnels, when the dialer goes through one.
    pace: Pace,
    /// The most connections the tunnel took when it last refused one, and until when that
    /// stands in for `BUDGET`.
    cap: (usize, u64),
}

impl Links {
    /// An idle connection to `server`, if one is kept.
    pub(super) fn take(&mut self, server: &XftpServer) -> Option<FileLink> {
        let at =
            (self.idle.iter()).position(|(l, _)| &l.server == server && l.session.is_idle())?;
        Some(self.idle.swap_remove(at).0)
    }

    /// Whether an idle connection to `server` is kept.
    pub(super) fn has_idle(&self, server: &XftpServer) -> bool {
        (self.idle.iter()).any(|(l, _)| &l.server == server && l.session.is_idle())
    }

    /// A connection whose command was answered: kept while it is ready and idle, else closed.
    pub(super) fn put(&mut self, link: FileLink, now: u64) {
        if !link.session.is_idle() {
            return self.close(link);
        }
        if self.idle.len() >= BUDGET {
            self.evict_oldest();
        }
        self.idle.push((link, now));
    }

    pub(super) fn close(&mut self, link: FileLink) {
        self.open = self.open.saturating_sub(1);
        link.close();
    }

    /// A new connection to `server`, or `None` while there is no room for it: past `BUDGET`
    /// only for a job's first command (`first`), as each job always had one, and through a
    /// tunnel only as fast as `Pace` lets.
    pub(super) fn dial(
        &mut self,
        dialer: &mut dyn Dialer,
        id: PipeId,
        server: &XftpServer,
        now: u64,
        first: bool,
    ) -> Option<Result<FileLink, XftpError>> {
        let budget = self.budget(now);
        let full = !first && self.open.saturating_sub(self.idle.len()) >= budget;
        if full || (dialer.tunnelled() && !self.pace.allow(now)) {
            return None;
        }
        while self.open >= budget && !self.idle.is_empty() {
            self.evict_oldest();
        }
        if self.open >= budget && !first {
            return None;
        }
        let link = FileLink::dial(dialer, id, server, now);
        if link.is_ok() {
            self.open += 1;
        }
        Some(link)
    }

    /// Connections past which only a job's first command dials: `BUDGET`, or fewer for a
    /// minute after the tunnel refused one.
    fn budget(&self, now: u64) -> usize {
        let (cap, until) = self.cap;
        if now < until { cap } else { BUDGET }
    }

    /// The tunnel refused `link` for this address, which other tabs and devices behind it
    /// share: for too many connections, then for a minute no more than are open now; for too
    /// many new ones, then no faster than it took.
    pub(super) fn refused(&mut self, link: &FileLink, now: u64) {
        if link.too_many {
            let open = self.open.saturating_sub(1).max(1); // `link` itself goes
            self.cap = (open, now + REFUSED_MS);
        } else {
            self.pace.refused(now);
        }
    }

    fn evict_oldest(&mut self) {
        let oldest = (self.idle.iter().enumerate()).min_by_key(|(_, (_, since))| *since);
        if let Some(at) = oldest.map(|(at, _)| at) {
            let (link, _) = self.idle.swap_remove(at);
            self.close(link);
        }
    }

    /// What pipe `id` reported, when it is an idle connection's; `false` when it is none of them.
    pub(super) fn on_input(
        &mut self,
        id: PipeId,
        input: PipeInput,
        now: u64,
        token: Option<&str>,
    ) -> bool {
        let Some(at) = (self.idle.iter()).position(|(l, _)| l.carrier.id == id) else {
            return false;
        };
        drop(self.idle[at].0.on_input(input, now, token));
        self.drop_down();
        true
    }

    /// Idle connections past their time, or that failed, close.
    pub(super) fn tick(&mut self, now: u64) {
        for (link, _) in &mut self.idle {
            drop(link.session.tick(now));
        }
        let expired = |since: u64| since.saturating_add(IDLE_MS) <= now;
        while let Some(at) = self.idle.iter().position(|(_, since)| expired(*since)) {
            let (link, _) = self.idle.swap_remove(at);
            self.close(link);
        }
        self.drop_down();
    }

    /// Sends what idle sessions have: PING answers, window updates.
    pub(super) fn flush(&mut self) {
        for (link, _) in &mut self.idle {
            drop(link.flush());
        }
        self.drop_down();
    }

    fn drop_down(&mut self) {
        while let Some(at) = self.idle.iter().position(|(l, _)| !l.session.is_idle()) {
            let (link, _) = self.idle.swap_remove(at);
            self.close(link);
        }
    }

    /// When the next idle connection is due to close, or a held dial may go.
    pub(super) fn next_deadline(&self) -> Option<u64> {
        (self.idle.iter())
            .map(|(_, since)| since.saturating_add(IDLE_MS))
            .chain(self.pace.next_deadline())
            .min()
    }

    pub(super) fn close_all(&mut self) {
        for (link, _) in std::mem::take(&mut self.idle) {
            self.close(link);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lowered_budget_stands_for_a_minute() {
        let mut l = Links {
            open: 2,
            ..Links::default()
        };
        assert_eq!(l.budget(0), BUDGET);
        l.cap = (2, 1_000 + REFUSED_MS);
        assert_eq!(l.budget(1_000), 2, "no more than the tunnel took");
        assert_eq!(l.budget(60_999), 2);
        assert_eq!(
            l.budget(61_000),
            BUDGET,
            "a minute later, the full budget again"
        );
    }
}
