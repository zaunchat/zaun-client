//! A job's next moves: more commands while there is room, a connection for each (kept or dialled), the commands out, their answers in (Pool.hs `run`, without threads).
use super::super::mem_files::MemFiles;
use super::super::transfers::FileDone;
use super::job::{Job, Lane};
use super::links::Links;
use super::work::Next;
use crate::smp::{Dialer, PipeId};
use crate::xftp::{Answer, SessionEvent, XftpError};

/// The first wait after a connection failed; it doubles up to `MAX_WAIT`.
const FIRST_WAIT: u64 = 1_000;
const MAX_WAIT: u64 = 30_000;

/// What driving a job needs from the runner.
pub(super) struct Ctx<'a> {
    pub(super) dialer: &'a mut dyn Dialer,
    pub(super) next_pipe: &'a mut PipeId,
    pub(super) mem: &'a MemFiles,
    pub(super) links: &'a mut Links,
    pub(super) now: u64,
}

impl Job {
    /// Moves the job as far as it goes without the network; its result once it is over.
    pub(super) fn drive(&mut self, cx: &mut Ctx<'_>) -> Option<FileDone> {
        loop {
            self.tell_verdict();
            if self.is_cancelled() || self.abandoned() {
                return Some(self.finish(Err(XftpError::Cancelled), cx.mem, cx.links, cx.now));
            }
            if let Some(e) = self.failed.take() {
                return Some(self.finish(Err(e), cx.mem, cx.links, cx.now));
            }
            while self.lanes.len() < self.work.lanes() {
                let links = &*cx.links;
                match (self.work).next(self.lanes.len(), |s| links.has_idle(s)) {
                    Ok(Next::Call(slot, call)) => self.lanes.push(Lane {
                        slot,
                        call,
                        sent: false,
                        link: None,
                    }),
                    Ok(Next::Wait) => break,
                    Ok(Next::Done(out)) => {
                        return Some(self.finish(Ok(out), cx.mem, cx.links, cx.now));
                    }
                    Err(e) => return Some(self.finish(Err(e), cx.mem, cx.links, cx.now)),
                }
            }
            if !self.send_out(cx) {
                return None;
            }
        }
    }

    /// Each command gets a connection, then goes out once it is ready; whether any failed on
    /// the way, which makes room for the next.
    fn send_out(&mut self, cx: &mut Ctx<'_>) -> bool {
        let mut failed = Vec::new();
        self.held = false;
        let mut holding = self.lanes.iter().filter(|l| l.link.is_some()).count();
        for (k, lane) in self.lanes.iter_mut().enumerate() {
            if lane.link.is_none() {
                lane.link = cx.links.take(&lane.call.server);
                if lane.link.is_some() {
                    holding += 1;
                }
            }
            if lane.link.is_none() && cx.now >= self.retry_at {
                *cx.next_pipe += 1;
                let (id, server) = (*cx.next_pipe, &lane.call.server);
                match cx.links.dial(cx.dialer, id, server, cx.now, holding == 0) {
                    Some(Ok(link)) => {
                        lane.link = Some(link);
                        holding += 1;
                    }
                    Some(Err(e)) => failed.push((k, e)),
                    None => self.held = true,
                }
            }
            let Some(link) = &mut lane.link else {
                continue;
            };
            if lane.sent || !link.session.is_idle() {
                continue;
            }
            let c = &*lane.call;
            let sent = (link.session).send(
                c.key.as_ref(),
                &c.entity,
                &c.cmd,
                &c.file,
                c.max_file,
                cx.now,
            );
            match sent {
                Ok(()) => lane.sent = true,
                Err(e) => failed.push((k, e)),
            }
        }
        let any = !failed.is_empty();
        for (k, e) in failed.into_iter().rev() {
            let lane = self.lanes.remove(k);
            self.answer(lane, Err(e), false, cx.links, cx.now);
        }
        any
    }

    /// What lane `k`'s session said: an answer, or that it ended before the command went out,
    /// which counts as a failed try of the command.
    pub(super) fn on_events(
        &mut self,
        k: usize,
        events: Vec<SessionEvent>,
        limited: bool,
        links: &mut Links,
        now: u64,
    ) {
        let mut answered = false;
        for event in events {
            let unsent = self.lanes.get(k).is_some_and(|l| !l.sent);
            match event {
                SessionEvent::Ready => self.failed_dials = 0,
                SessionEvent::Answer(answer) if !answered => {
                    answered = true;
                    let lane = self.lanes.remove(k);
                    self.answer(lane, answer, limited, links, now);
                }
                SessionEvent::Closed(_) if !answered && unsent && limited && self.others(k) => {
                    // The tunnel is full or busy for this address (other tabs, other devices
                    // behind the same address share it): this command waits for one of the
                    // job's own connections instead of counting a failed try.
                    answered = true;
                    if let Some(link) = self.lanes[k].link.take() {
                        links.refused(&link, now);
                        links.close(link);
                    }
                    self.held = true;
                }
                SessionEvent::Closed(e) if !answered && unsent => {
                    answered = true;
                    let lane = self.lanes.remove(k);
                    if limited && let Some(link) = &lane.link {
                        links.refused(link, now);
                    }
                    self.answer(lane, Err(e), limited, links, now);
                }
                SessionEvent::Answer(_) | SessionEvent::Closed(_) => {}
            }
        }
        self.tell_progress();
    }

    /// Whether a lane besides `k` holds a connection.
    fn others(&self, k: usize) -> bool {
        (self.lanes.iter().enumerate()).any(|(j, l)| j != k && l.link.is_some())
    }

    /// Tells the engine how far the transfer got, counting what the commands out have moved.
    pub(super) fn tell_progress(&mut self) {
        let in_flight: Vec<_> = (self.lanes.iter())
            .filter(|l| l.sent)
            .filter_map(|l| l.link.as_ref().map(|link| link.session.progress()))
            .collect();
        let (done, total) = self.work.progress(&in_flight);
        self.throttle.tell(done, total, &self.tx);
    }

    /// A command is answered. Its connection is kept for the next one unless a temporary
    /// failure says to try on a fresh one; a failed connection also waits before the next dial.
    fn answer(&mut self, lane: Lane, answer: Answer, limited: bool, links: &mut Links, now: u64) {
        let temporary = answer.as_ref().err().is_some_and(XftpError::is_temporary);
        if let Some(link) = lane.link {
            if temporary {
                links.close(link);
            } else {
                links.put(link, now);
            }
        }
        if let Err(e) = &answer
            && (matches!(e, XftpError::Connect(_)) || limited)
        {
            self.failed_dials += 1;
            let wait = FIRST_WAIT << self.failed_dials.min(5).saturating_sub(1);
            self.retry_at = now
                + if limited {
                    MAX_WAIT
                } else {
                    wait.min(MAX_WAIT)
                };
        }
        if let Err(e) = self.work.on_answer(lane.slot, answer) {
            self.failed = Some(e);
        }
    }
}
