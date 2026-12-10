//! One transfer in the runner: its machine, and its commands out, each with the connection it goes on.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::Sender;

use super::super::mem_files::MemFiles;
use super::super::outcome::{recipients_for, upload_done};
use super::super::queued::FileJob;
use super::super::stream::{FileStream, STREAM_AHEAD, STREAM_CACHE};
use super::super::throttle::Throttle;
use super::super::transfers::{DownloadReq, FileDone, FileKey};
use super::link::FileLink;
use super::links::Links;
use super::work::{Out, Work};
use crate::engine::jobs::JobDone;
use crate::xftp::{Call, MemDownload, MemStream, MemUpload, XftpError};

pub(super) struct Job {
    key: FileKey,
    job: u64,
    cancel: Arc<AtomicBool>,
    pub(super) tx: Sender<JobDone>,
    pub(super) work: Work,
    /// The commands in hand. Bounded by `Work::lanes`.
    pub(super) lanes: Vec<Lane>,
    /// A failure the machine reported; the job ends with it.
    pub(super) failed: Option<XftpError>,
    /// No dial before this, after connections failed.
    pub(super) retry_at: u64,
    /// A command waits for room to dial, which the runner's other connections make.
    pub(super) held: bool,
    pub(super) failed_dials: u32,
    pub(super) throttle: Throttle,
}

/// A command in hand: its slot in the machine, whether it went out, and its connection.
pub(super) struct Lane {
    pub(super) slot: usize,
    pub(super) call: Box<Call>,
    pub(super) sent: bool,
    pub(super) link: Option<FileLink>,
}

fn upload(req: &super::super::transfers::UploadReq, mem: &MemFiles) -> Result<Work, XftpError> {
    let recipients = recipients_for(req.members);
    let made = mem.with_bytes(&req.source, |b| {
        MemUpload::planned(b, &req.name, &req.servers, recipients, None, req.plan)
    });
    let machine =
        made.unwrap_or_else(|| Err(XftpError::File("the file is not in memory".into())))?;
    Ok(Work::Upload {
        machine: Box::new(machine),
        members: req.members,
        source: req.source.clone(),
    })
}

fn stream(req: &DownloadReq) -> Result<Work, XftpError> {
    let machine = MemStream::new(&req.description, req.max_size, STREAM_CACHE, STREAM_AHEAD)?;
    Ok(Work::Stream {
        stream: FileStream::new(machine, Arc::clone(&req.cancel)),
        told: false,
    })
}

/// What a stream's file is called in the engine's records: it is never held whole anywhere.
fn stream_path(key: FileKey) -> PathBuf {
    PathBuf::from(format!("/stream/{}/{}", key.friend, key.item))
}

impl Job {
    /// The job, or at once its result when the transfer cannot start.
    pub(super) fn start(
        job: FileJob,
        tx: Sender<JobDone>,
        mem: &MemFiles,
    ) -> Result<Self, FileDone> {
        let (key, run, cancel, work) = match job {
            FileJob::Upload(req) => match upload(&req, mem) {
                Ok(work) => (req.key, req.job, req.cancel, work),
                Err(e) => {
                    mem.take(&req.source); // nothing will send it now
                    return Err(upload_done(
                        req.key,
                        req.job,
                        req.members,
                        Err(e.to_string()),
                    ));
                }
            },
            FileJob::Download(req) => {
                match MemDownload::new(&req.description, mem.limit().min(req.max_size)) {
                    Ok(m) => (req.key, req.job, req.cancel, Work::Download(Box::new(m))),
                    Err(e) => {
                        let (key, job, result) = (req.key, req.job, Err(e.to_string()));
                        return Err(FileDone::Downloaded { key, job, result });
                    }
                }
            }
            FileJob::Stream(req) => match stream(&req) {
                Ok(work) => (req.key, req.job, req.cancel, work),
                Err(e) => {
                    let (key, job, result) = (req.key, req.job, Err(e.to_string()));
                    return Err(FileDone::Downloaded { key, job, result });
                }
            },
        };
        Ok(Self {
            key,
            job: run,
            cancel,
            tx,
            work,
            lanes: Vec::new(),
            failed: None,
            retry_at: 0,
            held: false,
            failed_dials: 0,
            throttle: Throttle::new(key, run),
        })
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The stream this job fetches for, when it is one.
    pub(super) fn stream(&self) -> Option<(FileKey, &FileStream)> {
        match &self.work {
            Work::Stream { stream, .. } => Some((self.key, stream)),
            Work::Upload { .. } | Work::Download(_) => None,
        }
    }

    /// Tells the engine a stream's whole-file verdict, once, as a download's result: the
    /// stream goes on serving reads after it.
    pub(super) fn tell_verdict(&mut self) {
        let Work::Stream { stream, told } = &mut self.work else {
            return;
        };
        if *told {
            return;
        }
        let Some(verdict) = stream.verdict() else {
            return;
        };
        *told = true;
        let result = verdict.map(|_| stream_path(self.key)).map_err(|f| f.detail);
        let (key, job) = (self.key, self.job);
        let _ = self
            .tx
            .send(JobDone::File(FileDone::Downloaded { key, job, result })); // the engine is gone
    }

    /// A stream whose checks are done and whose reader let it go: nothing will read it. One no
    /// reader took yet stays: its reader may come only after the last chunk, as it does for a
    /// file of one chunk, whose first chunk is also its last. Whoever opened it closes it on
    /// giving up (zaun-client's `openAttachment` does).
    pub(super) fn abandoned(&self) -> bool {
        matches!(&self.work, Work::Stream { stream, told: true } if stream.let_go())
    }

    /// The job's result for the engine; its idle connections are kept for others, the rest
    /// close, and its file leaves memory or arrives.
    pub(super) fn finish(
        &mut self,
        out: Result<Out, XftpError>,
        mem: &MemFiles,
        links: &mut Links,
        now: u64,
    ) -> FileDone {
        for lane in self.lanes.drain(..) {
            if let Some(link) = lane.link {
                links.put(link, now);
            }
        }
        let (key, job) = (self.key, self.job);
        match (&self.work, out) {
            (
                Work::Upload {
                    members, source, ..
                },
                out,
            ) => {
                mem.take(source);
                let up = match out {
                    Ok(Out::Uploaded(u)) => Ok(u),
                    Ok(Out::Fetched(_)) => Err("a download's result".to_owned()),
                    Err(e) => Err(e.to_string()),
                };
                upload_done(key, job, *members, up)
            }
            (Work::Download(_), out) => {
                let result = match out {
                    Ok(Out::Fetched(f)) => {
                        (mem.put(&f.file_name, f.bytes, true)).map_err(|e| e.detail)
                    }
                    Ok(Out::Uploaded(_)) => Err("an upload's result".to_owned()),
                    Err(e) => Err(e.to_string()),
                };
                FileDone::Downloaded { key, job, result }
            }
            (Work::Stream { stream, .. }, out) => {
                let why = match out {
                    Ok(_) => XftpError::Unexpected("a stream's end"),
                    Err(e) => e,
                };
                stream.with(|m| m.fail(&why));
                let result = Err(why.to_string());
                FileDone::Downloaded { key, job, result }
            }
        }
    }
}
