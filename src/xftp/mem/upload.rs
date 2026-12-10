//! Uploading a file held in memory: encrypt it whole, then its chunks (several at once if the driver wants), then the descriptions (Agent.hs `encryptFileForUpload`, send workers).
use crate::crypto::{CbNonce, SbKey, random_array, sha512};
use crate::types::model::ChunkPlan;

use super::super::address::XftpServer;
use super::super::chunk_plan::plan_chunk_sizes;
use super::super::chunks::{ChunkSpec, FILE_SIZE_LEN, MAX_FILE_SIZE_HARD, prepare_chunk_specs};
use super::super::error::XftpError;
use super::super::file_encrypt::encrypt_bytes;
use super::super::file_header::FileHeader;
use super::super::upload_descr::{Sealed, SentChunk, Uploaded, uploaded};
use super::super::version::AUTH_TAG_SIZE;
use super::step::{Answer, Call, Step};
use super::upload_chunk::ChunkWork;

/// Holds the encrypted file until the last chunk is up: about the file's size, plus the chunk
/// of each command out.
pub struct MemUpload {
    sealed: Sealed,
    encrypted: Vec<u8>,
    specs: Vec<ChunkSpec>,
    servers: Vec<XftpServer>,
    recipients: usize,
    storage_hours: Option<u32>,
    /// Each chunk once it is up, in order. Bounded by `specs`, as is `work`.
    sent: Vec<Option<SentChunk>>,
    /// The chunks under way, and whether each has a command out.
    work: Vec<Option<(ChunkWork, bool)>>,
    /// The chunk `next_step` asked for, for `on_answer`.
    solo: Option<usize>,
}

impl MemUpload {
    /// Encrypts `content` under a fresh key, with `name` in its header, for `recipients`.
    pub fn new(
        content: &[u8],
        name: &str,
        servers: &[XftpServer],
        recipients: usize,
        storage_hours: Option<u32>,
    ) -> Result<Self, XftpError> {
        let plan = ChunkPlan::Default;
        Self::planned(content, name, servers, recipients, storage_hours, plan)
    }

    /// [`new`](Self::new), its chunks cut by `plan`.
    pub fn planned(
        content: &[u8],
        name: &str,
        servers: &[XftpServer],
        recipients: usize,
        storage_hours: Option<u32>,
        plan: ChunkPlan,
    ) -> Result<Self, XftpError> {
        if servers.is_empty() {
            return Err(XftpError::NoServers);
        }
        let header = FileHeader {
            file_name: name.to_owned(),
            file_extra: None,
        }
        .encode()?;
        let payload = (header.len() + content.len()) as u64;
        if payload > MAX_FILE_SIZE_HARD {
            return Err(XftpError::File(
                "the file is larger than XFTP allows".into(),
            ));
        }
        let sizes = plan_chunk_sizes(payload + FILE_SIZE_LEN + AUTH_TAG_SIZE as u64, plan);
        let enc_size = sizes.iter().map(|s| u64::from(*s)).sum();
        let (key, nonce) = (SbKey::random()?, CbNonce::random()?);
        let encrypted = encrypt_bytes(content, &header, &key, &nonce, enc_size)?;
        let digest = sha512(&encrypted).to_vec();
        Ok(Self {
            sealed: Sealed {
                key,
                nonce,
                digest,
                enc_size,
            },
            encrypted,
            sent: (0..sizes.len()).map(|_| None).collect(),
            work: (0..sizes.len()).map(|_| None).collect(),
            specs: prepare_chunk_specs(&sizes),
            servers: servers.to_vec(),
            recipients: recipients.max(1),
            storage_hours,
            solo: None,
        })
    }

    /// The encrypted size: what progress counts to.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.sealed.enc_size
    }

    /// Encrypted bytes on the servers so far.
    #[must_use]
    pub fn done(&self) -> u64 {
        (self.sent.iter().flatten())
            .map(|c| u64::from(c.spec.size))
            .sum()
    }

    /// Whether a command out moves a chunk, so its progress counts.
    #[must_use]
    pub fn is_putting(&self) -> bool {
        (self.work.iter().flatten()).any(|(w, out)| *out && w.is_putting())
    }

    /// Whether every chunk is up, so `finish` gives the descriptions.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.sent.iter().all(Option::is_some)
    }

    /// The next command, or the descriptions once every chunk is up; one command at a time.
    pub fn next_step(&mut self) -> Result<Step<Uploaded>, XftpError> {
        match self.next_call()? {
            Some((chunk, call)) => {
                self.solo = Some(chunk);
                Ok(Step::Call(call))
            }
            None => self.finish().map(Step::Done),
        }
    }

    /// The answer to the last command from `next_step`; an `Err` ends the upload.
    pub fn on_answer(&mut self, answer: Answer) -> Result<(), XftpError> {
        let Some(chunk) = self.solo.take() else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        self.answer(chunk, answer)
    }

    /// The next command of a chunk under way that has none out, else the first of a chunk not
    /// started, with the chunk's index; `None` when every chunk is up or has a command out.
    /// Several may be out at once, each answered with `answer`.
    pub fn next_call(&mut self) -> Result<Option<(usize, Box<Call>)>, XftpError> {
        let idle = |w: &Option<(ChunkWork, bool)>| matches!(w, Some((_, false)));
        let fresh = |(i, w): (usize, &Option<(ChunkWork, bool)>)| {
            (w.is_none() && self.sent[i].is_none()).then_some(i)
        };
        let i = match self.work.iter().position(idle) {
            Some(i) => i,
            None => {
                let Some(i) = self.work.iter().enumerate().find_map(fresh) else {
                    return Ok(None);
                };
                let first = usize::from(random_array::<1>()?[0]);
                let w = ChunkWork::new(self.specs[i], &self.encrypted, self.recipients, first)?;
                self.work[i] = Some((w, false));
                i
            }
        };
        let Some((w, out)) = &mut self.work[i] else {
            return Err(XftpError::Unexpected("no chunk in hand"));
        };
        *out = true;
        let call = w.call(&self.servers, self.storage_hours, &self.encrypted);
        Ok(Some((i, Box::new(call))))
    }

    /// The answer to chunk `i`'s command; an `Err` ends the upload.
    pub fn answer(&mut self, i: usize, answer: Answer) -> Result<(), XftpError> {
        let Some(Some((w, out))) = self
            .work
            .get_mut(i)
            .filter(|w| matches!(w, Some((_, true))))
        else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        *out = false;
        if let Some(chunk) = w.on_answer(answer, &self.servers)? {
            self.sent[i] = Some(chunk);
            self.work[i] = None;
        }
        Ok(())
    }

    /// The descriptions, once every chunk is up (`complete`).
    pub fn finish(&self) -> Result<Uploaded, XftpError> {
        let sent = (self.sent.iter().cloned())
            .collect::<Option<Vec<SentChunk>>>()
            .ok_or(XftpError::Unexpected("chunks still to put up"))?;
        uploaded(&self.sealed, &sent, self.recipients)
            .ok_or(XftpError::Unexpected("chunk without recipient"))
    }
}
