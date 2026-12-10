//! Transfers without threads: driven by pipe reports and one timer, at most two at a time besides the streams, over connections kept between commands.
use std::collections::VecDeque;

use crossbeam_channel::{Receiver, Sender};

use super::super::mem_files::MemFiles;
use super::super::queued::FileJob;
use super::super::stream::FileStream;
use super::super::transfers::{FileDone, FileKey};
use super::drive::Ctx;
use super::job::Job;
use super::links::Links;
use crate::engine::jobs::JobDone;
use crate::smp::{Dialer, PipeId, PipeInput};

/// Transfers running at once, like the native worker threads; each holds a connection or more.
const WORKERS: usize = 2;
/// Files read while they download, at once, besides the transfers; each holds a connection or
/// more while it fetches.
const STREAMS: usize = 4;
/// Pipe ids above this are the runner's; the relay pool counts up from 1 and never gets here.
pub(super) const FILE_PIPES: PipeId = 1 << 48;

pub struct FileRunner {
    jobs: Receiver<(FileJob, Sender<JobDone>)>,
    /// Waiting their turn; bounded by the engine, which starts at most `files::MAX_ACTIVE`.
    waiting: VecDeque<(FileJob, Sender<JobDone>)>,
    /// At most `WORKERS` transfers and `STREAMS` streams; a transfer leaves when it posts its
    /// result, a stream when it is closed or fails, or its checks are done and its reader let
    /// it go.
    running: Vec<Job>,
    dialer: Box<dyn Dialer>,
    /// Every connection's count, and the idle ones kept for the next command.
    links: Links,
    next_pipe: PipeId,
    token: Option<String>,
    mem: MemFiles,
}

impl FileRunner {
    #[must_use]
    pub fn new(
        jobs: Receiver<(FileJob, Sender<JobDone>)>,
        dialer: Box<dyn Dialer>,
        token: Option<String>,
        mem: MemFiles,
    ) -> Self {
        Self {
            jobs,
            waiting: VecDeque::new(),
            running: Vec::new(),
            dialer,
            links: Links::default(),
            next_pipe: FILE_PIPES,
            token,
            mem,
        }
    }

    /// Whether pipe `id` is one of the runner's.
    #[must_use]
    pub fn owns(id: PipeId) -> bool {
        id > FILE_PIPES
    }

    /// What pipe `id` reported; news of a pipe no job holds any more is ignored.
    pub fn on_input(&mut self, id: PipeId, input: PipeInput, now: u64) {
        let token = self.token.as_deref();
        let mut input = Some(input);
        for job in &mut self.running {
            let Some(i) = input.take() else { break };
            input = job.on_input(id, i, token, &mut self.links, now);
        }
        if let Some(i) = input {
            self.links.on_input(id, i, now, token);
        }
        self.settle(now);
    }

    /// New transfers start, deadlines pass, due connections are dialled.
    pub fn tick(&mut self, now: u64) {
        while let Ok((job, tx)) = self.jobs.try_recv() {
            match job {
                FileJob::Stream(_) => self.start_stream(job, tx),
                FileJob::Upload(_) | FileJob::Download(_) => self.waiting.push_back((job, tx)),
            }
        }
        for job in &mut self.running {
            job.tick(&mut self.links, now);
        }
        self.links.tick(now);
        self.settle(now);
    }

    /// Sends what the sessions have for their pipes; call after every input.
    pub fn flush(&mut self, now: u64) {
        for job in &mut self.running {
            job.flush(&mut self.links, now);
        }
        self.links.flush();
        self.settle(now);
    }

    /// The stream of `key`'s file while it is open, taken by a reader
    /// ([`FileStream::take`]): it ends once its checks are done and the reader let it go.
    #[must_use]
    pub fn stream(&self, key: FileKey) -> Option<FileStream> {
        (self.running.iter().filter_map(Job::stream))
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.take())
    }

    /// A stream starts at once, in a place of its own, so a long read never holds up transfers.
    fn start_stream(&mut self, job: FileJob, tx: Sender<JobDone>) {
        let open = self.running.iter().filter(|j| j.stream().is_some()).count();
        if open >= STREAMS {
            if let FileJob::Stream(req) = job {
                let (key, job) = (req.key, req.job);
                let result = Err("too many files are being read at once".to_owned());
                let _ = tx.send(JobDone::File(FileDone::Downloaded { key, job, result })); // the engine is gone
            }
            return;
        }
        match Job::start(job, tx.clone(), &self.mem) {
            Ok(job) => self.running.push(job),
            Err(done) => drop(tx.send(JobDone::File(done))), // the engine is gone
        }
    }

    /// When `tick` next has work, if ever.
    #[must_use]
    pub fn next_deadline(&self) -> Option<u64> {
        let each = self.running.iter().filter_map(Job::next_deadline);
        let soonest = each.chain(self.links.next_deadline()).min();
        if self.waiting.is_empty() {
            soonest
        } else {
            Some(0)
        }
    }

    /// Every transfer stops; their results go nowhere, as the engine is closing too.
    pub fn close(&mut self) {
        for mut job in self.running.drain(..) {
            for lane in job.lanes.drain(..) {
                if let Some(link) = lane.link {
                    self.links.close(link);
                }
            }
            if let Some((_, stream)) = job.stream() {
                stream.close();
            }
        }
        self.links.close_all();
        self.waiting.clear();
    }

    /// Starts waiting transfers in free places and drives every running one; the finished
    /// post their results and make room.
    fn settle(&mut self, now: u64) {
        loop {
            while self.running.iter().filter(|j| j.stream().is_none()).count() < WORKERS
                && let Some((job, tx)) = self.waiting.pop_front()
            {
                match Job::start(job, tx.clone(), &self.mem) {
                    Ok(job) => self.running.push(job),
                    Err(done) => drop(tx.send(JobDone::File(done))), // the engine is gone
                }
            }
            let mut cx = Ctx {
                dialer: &mut *self.dialer,
                next_pipe: &mut self.next_pipe,
                mem: &self.mem,
                links: &mut self.links,
                now,
            };
            let before = self.running.len();
            self.running.retain_mut(|job| match job.drive(&mut cx) {
                Some(done) => {
                    let _ = job.tx.send(JobDone::File(done)); // the engine is gone
                    false
                }
                None => true,
            });
            if self.running.len() == before || self.waiting.is_empty() {
                return;
            }
        }
    }
}
