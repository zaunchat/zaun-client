//! What the engine asks of the network for a file, and how a result comes back (never on the engine thread).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::types::model::{ChatRef, ChunkPlan};
use crossbeam_channel::Sender;

use crate::engine::jobs::JobDone;
use crate::xftp::XftpServer;
use crate::xftp::description::FileDescription;

/// Which file item a job belongs to. `friend` names the conversation: a friend's number, or
/// for a group's file the group's number negated, so the two never meet (both count from 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileKey {
    pub friend: i64,
    pub item: i64,
}

impl FileKey {
    #[must_use]
    pub const fn of(chat: ChatRef, item: i64) -> Self {
        Self {
            friend: owner(chat),
            item,
        }
    }

    #[must_use]
    pub const fn chat(self) -> ChatRef {
        chat_of(self.friend)
    }

    /// A file put up once (`Request::UploadFile`), numbered `id`: no conversation's, since
    /// friends and groups count from 1.
    #[must_use]
    pub const fn shared(id: i64) -> Self {
        Self {
            friend: 0,
            item: id,
        }
    }

    #[must_use]
    pub const fn is_shared(self) -> bool {
        self.friend == 0
    }
}

/// The number a conversation's file records and jobs are keyed by (`FileKey::friend`).
#[must_use]
pub const fn owner(chat: ChatRef) -> i64 {
    match chat {
        ChatRef::Direct(f) => f,
        ChatRef::Group(g) => -g,
    }
}

#[must_use]
pub const fn chat_of(owner: i64) -> ChatRef {
    if owner < 0 {
        ChatRef::Group(-owner)
    } else {
        ChatRef::Direct(owner)
    }
}

#[cfg_attr(
    not(feature = "native"),
    allow(dead_code, reason = "read by the XFTP transfers, which need threads")
)]
pub struct UploadReq {
    pub key: FileKey,
    /// A group's file is made for each of this many members, one description each; `None`
    /// for a friend's.
    pub members: Option<usize>,
    /// Which run this is: a result of an older run of the same file is ignored.
    pub job: u64,
    pub source: PathBuf,
    pub name: String,
    pub work_dir: PathBuf,
    pub servers: Vec<XftpServer>,
    /// How the file is cut into chunks.
    pub plan: ChunkPlan,
    pub cancel: Arc<AtomicBool>,
}

#[cfg_attr(
    not(feature = "native"),
    allow(dead_code, reason = "read by the XFTP transfers, which need threads")
)]
pub struct DownloadReq {
    pub key: FileKey,
    pub job: u64,
    pub description: FileDescription,
    pub work_dir: PathBuf,
    pub dest_dir: PathBuf,
    /// The most encrypted bytes to fetch: the size the offer allows (`maxRcvSize`).
    pub max_size: u64,
    pub cancel: Arc<AtomicBool>,
}

/// More recipients for a file put up once: `count` new descriptions made with the sender's.
#[cfg_attr(
    not(feature = "native"),
    allow(dead_code, reason = "read by the XFTP transfers, which need threads")
)]
pub struct AddReq {
    pub key: FileKey,
    pub job: u64,
    pub sender: FileDescription,
    pub count: usize,
    pub cancel: Arc<AtomicBool>,
}

/// Why recipients were not added; `gone` when the servers no longer have the file.
#[derive(Debug)]
pub struct AddFailed {
    pub gone: bool,
    pub detail: String,
}

/// What a file put up once made: the sender's description, kept to add recipients and to
/// delete the file, and the spare recipient descriptions.
#[derive(Debug)]
pub struct SharedSent {
    pub sender: String,
    pub descriptions: Vec<String>,
    pub expires: Option<i64>,
}

/// What an upload made for the friend.
#[derive(Debug)]
pub struct Sent {
    /// The recipient description's YAML.
    pub description: String,
    /// When the servers may drop it, epoch seconds.
    pub expires: Option<i64>,
}

/// What an upload made for a group's members: one description each, in the order asked.
#[derive(Debug)]
pub struct SentToMembers {
    pub descriptions: Vec<String>,
    pub expires: Option<i64>,
}

/// A job's result, posted to the engine thread. Progress is already throttled: a message's
/// file in 5% steps, a file put up once in 1% steps of its bytes.
#[derive(Debug)]
pub enum FileDone {
    Progress {
        key: FileKey,
        job: u64,
        percent: u8,
    },
    /// Encrypted bytes of a file put up once (`FileKey::shared`) handed to the servers so far,
    /// of `total`.
    UploadProgress {
        key: FileKey,
        job: u64,
        sent: u64,
        total: u64,
    },
    Uploaded {
        key: FileKey,
        job: u64,
        result: Result<Sent, String>,
    },
    /// A group's upload (`UploadReq::members`).
    UploadedForMembers {
        key: FileKey,
        job: u64,
        result: Result<SentToMembers, String>,
    },
    Downloaded {
        key: FileKey,
        job: u64,
        result: Result<PathBuf, String>,
    },
    /// A file put up once (`FileKey::shared`).
    SharedUploaded {
        key: FileKey,
        job: u64,
        result: Result<SharedSent, String>,
    },
    /// New recipient descriptions for a file put up once.
    RecipientsAdded {
        key: FileKey,
        job: u64,
        result: Result<Vec<String>, AddFailed>,
    },
}

/// The network side of files. Each call returns at once; the result arrives on `tx`.
pub trait Transfers: Send {
    fn upload(&mut self, req: UploadReq, tx: Sender<JobDone>);
    fn download(&mut self, req: DownloadReq, tx: Sender<JobDone>);
    /// A download read while it runs, for a client that holds files in memory; the result
    /// comes once every chunk went through the whole-file checks. Elsewhere it fails at once.
    fn stream(&mut self, req: DownloadReq, tx: Sender<JobDone>) {
        let (key, job) = (req.key, req.job);
        let result =
            Err("reading a file while it downloads is not available in this build".to_owned());
        let _ = tx.send(JobDone::File(FileDone::Downloaded { key, job, result })); // the engine is gone
    }
    fn add_recipients(&mut self, req: AddReq, tx: Sender<JobDone>);
    /// Takes a file off the servers with its sender description; nothing comes back, and a
    /// file the servers dropped already is fine.
    fn delete_remote(&mut self, sender: FileDescription);
}

/// Before the start has set files up: every transfer fails at once.
#[derive(Debug, Default)]
pub struct NoTransfers;

impl Transfers for NoTransfers {
    fn upload(&mut self, req: UploadReq, tx: Sender<JobDone>) {
        let result = Err("files are not set up".to_owned());
        let _ = tx.send(JobDone::File(FileDone::Uploaded {
            key: req.key,
            job: req.job,
            result,
        })); // the engine is gone
    }

    fn download(&mut self, req: DownloadReq, tx: Sender<JobDone>) {
        let result = Err("files are not set up".to_owned());
        let _ = tx.send(JobDone::File(FileDone::Downloaded {
            key: req.key,
            job: req.job,
            result,
        })); // the engine is gone
    }

    fn add_recipients(&mut self, req: AddReq, tx: Sender<JobDone>) {
        let result = Err(AddFailed {
            gone: false,
            detail: "files are not set up".to_owned(),
        });
        let _ = tx.send(JobDone::File(FileDone::RecipientsAdded {
            key: req.key,
            job: req.job,
            result,
        })); // the engine is gone
    }

    fn delete_remote(&mut self, _sender: FileDescription) {}
}
