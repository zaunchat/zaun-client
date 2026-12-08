//! A transfer layer that answers at once from what a test scripted.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crossbeam_channel::Sender;

use crate::engine::files::transfers::{
    AddFailed, AddReq, DownloadReq, Sent, SharedSent, UploadReq,
};
use crate::engine::files::{FileDone, FileKey, Transfers};
use crate::engine::jobs::JobDone;
use crate::xftp::description::FileDescription;

#[derive(Debug, Default)]
pub struct Script {
    /// Answer each job at once; otherwise it stays running until the test posts a result.
    pub hold: bool,
    pub fail: bool,
    /// The recipient description an upload makes.
    pub description: String,
    /// The name a download saves the file under.
    pub save_as: String,
    pub uploads: Vec<FileKey>,
    /// How each upload was to be cut into chunks, in order.
    pub plans: Vec<crate::types::model::ChunkPlan>,
    pub downloads: Vec<FileKey>,
    /// Downloads to read while they run; they stay running until the test posts a result.
    pub streams: Vec<FileKey>,
    /// The most bytes each download was allowed to fetch.
    pub max_sizes: Vec<u64>,
    pub flags: Vec<(FileKey, Arc<std::sync::atomic::AtomicBool>)>,
    /// The run number of each job started, in order.
    pub jobs: Vec<u64>,
    /// The recipients each `add_recipients` asked for, in order.
    pub adds: Vec<usize>,
    /// An `add_recipients` answers that the servers no longer have the file.
    pub gone: bool,
    /// Files taken off the servers.
    pub deleted: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Fake(pub Arc<Mutex<Script>>);

impl Fake {
    pub fn with<R>(&self, f: impl FnOnce(&mut Script) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Transfers for Fake {
    fn upload(&mut self, req: UploadReq, tx: Sender<JobDone>) {
        let key = req.key;
        let (hold, fail, description) = self.with(|s| {
            s.uploads.push(key);
            s.plans.push(req.plan);
            s.jobs.push(req.job);
            s.flags.push((key, req.cancel));
            (s.hold, s.fail, s.description.clone())
        });
        if !hold && key.is_shared() {
            let result = if fail {
                Err("no server".to_owned())
            } else {
                Ok(SharedSent {
                    sender: sender_description(),
                    descriptions: (1..=4).map(|n| format!("{description}#{n}")).collect(),
                    expires: Some(1_800_000_000),
                })
            };
            let job = req.job;
            let done = FileDone::SharedUploaded { key, job, result };
            tx.send(JobDone::File(done)).unwrap();
            return;
        }
        if !hold {
            let result = if fail {
                Err("no server".to_owned())
            } else {
                Ok(Sent {
                    description,
                    expires: Some(1_800_000_000),
                })
            };
            tx.send(JobDone::File(FileDone::Uploaded {
                key,
                job: req.job,
                result,
            }))
            .unwrap();
        }
    }

    fn add_recipients(&mut self, req: AddReq, tx: Sender<JobDone>) {
        if self.with(|s| s.hold) {
            self.with(|s| {
                s.adds.push(req.count);
                s.jobs.push(req.job);
            });
            return;
        }
        let result = self.add(&req);
        let (key, job) = (req.key, req.job);
        tx.send(JobDone::File(FileDone::RecipientsAdded {
            key,
            job,
            result,
        }))
        .unwrap();
    }

    fn delete_remote(&mut self, _sender: FileDescription) {
        self.with(|s| s.deleted += 1);
    }

    fn stream(&mut self, req: DownloadReq, _tx: Sender<JobDone>) {
        self.with(|s| {
            s.streams.push(req.key);
            s.max_sizes.push(req.max_size);
            s.jobs.push(req.job);
            s.flags.push((req.key, req.cancel));
        });
    }

    fn download(&mut self, req: DownloadReq, tx: Sender<JobDone>) {
        let key = req.key;
        let (hold, fail, name) = self.with(|s| {
            s.downloads.push(key);
            s.max_sizes.push(req.max_size);
            s.jobs.push(req.job);
            s.flags.push((key, req.cancel));
            (s.hold, s.fail, s.save_as.clone())
        });
        if !hold {
            let result = if fail {
                Err("no server".to_owned())
            } else {
                let path: PathBuf = req.dest_dir.join(name);
                std::fs::create_dir_all(&req.dest_dir).unwrap();
                std::fs::write(&path, b"fetched").unwrap();
                Ok(path)
            };
            tx.send(JobDone::File(FileDone::Downloaded {
                key,
                job: req.job,
                result,
            }))
            .unwrap();
        }
    }
}

impl Fake {
    fn add(&self, req: &AddReq) -> Result<Vec<String>, AddFailed> {
        self.with(|s| {
            s.adds.push(req.count);
            s.jobs.push(req.job);
            if s.gone || s.fail {
                let detail = "no file".to_owned();
                return Err(AddFailed {
                    gone: s.gone,
                    detail,
                });
            }
            let first: usize = s.adds.iter().sum::<usize>() - req.count + 5;
            let d = &s.description;
            Ok((first..first + req.count)
                .map(|n| format!("{d}#{n}"))
                .collect())
        })
    }
}

/// A sender description the engine can read back, for adding recipients and deleting.
pub fn sender_description() -> String {
    let mut fd = FileDescription::parse(&super::known()).unwrap();
    fd.party = crate::xftp::description::Party::Sender;
    crate::xftp::description::encode_description(&fd)
}
