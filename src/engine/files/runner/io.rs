//! A job's connections as the runner sees them: which one a pipe is, their timers, their bytes out, and when the job next has work.
use super::job::Job;
use super::links::Links;
use crate::smp::{PipeId, PipeInput};
use crate::xftp::SessionEvent;

impl Job {
    /// What pipe `id` reported, when it is one of this job's connections; `input` is given
    /// back when it is not.
    pub(super) fn on_input(
        &mut self,
        id: PipeId,
        input: PipeInput,
        token: Option<&str>,
        links: &mut Links,
        now: u64,
    ) -> Option<PipeInput> {
        let held = |l: &super::job::Lane| l.link.as_ref().is_some_and(|l| l.carrier.id == id);
        let Some(k) = self.lanes.iter().position(held) else {
            return Some(input);
        };
        if let Some(link) = &mut self.lanes[k].link {
            let (events, limited) = link.on_input(input, now, token);
            self.on_events(k, events, limited, links, now);
        }
        None
    }

    /// Deadlines pass on each connection.
    pub(super) fn tick(&mut self, links: &mut Links, now: u64) {
        self.each_link(links, now, |link| link.session.tick(now));
    }

    /// Each session's bytes go out on its pipe.
    pub(super) fn flush(&mut self, links: &mut Links, now: u64) {
        self.each_link(links, now, super::link::FileLink::flush);
    }

    fn each_link(
        &mut self,
        links: &mut Links,
        now: u64,
        mut f: impl FnMut(&mut super::link::FileLink) -> Vec<SessionEvent>,
    ) {
        let said: Vec<_> = (self.lanes.iter_mut().enumerate())
            .filter_map(|(k, l)| l.link.as_mut().map(|link| (k, f(link))))
            .collect();
        // From the last lane back: an answer takes its lane out of the list.
        for (k, events) in said.into_iter().rev() {
            self.on_events(k, events, false, links, now);
        }
    }

    /// When the job next has work without news from a pipe: a session's deadline, or the end
    /// of the wait before the next dial. A command held for room has none here: an answer, a
    /// kept connection closing or the pace's window moving (`Links::next_deadline`) makes it.
    pub(super) fn next_deadline(&self) -> Option<u64> {
        let waits = self.lanes.iter().any(|l| l.link.is_none()) && !self.held;
        let sessions = (self.lanes.iter())
            .filter_map(|l| l.link.as_ref().and_then(|l| l.session.next_deadline()));
        sessions.chain(waits.then_some(self.retry_at)).min()
    }
}
