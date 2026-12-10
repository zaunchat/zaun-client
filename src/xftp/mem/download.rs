//! Downloading a file into memory from its description: each chunk from its replicas in turn, several chunks at once, then the checks and the decryption (Agent.hs receive workers, `downloadFileChunk`).
use crate::crypto::{Alg, KeyPair, PrivateKey};

use super::super::address::XftpServer;
use super::super::chunk_open::{fetched_len, open_fetched};
use super::super::commands::Command;
use super::super::description::FileDescription;
use super::super::error::XftpError;
use super::step::{Answer, Call, Step, Tries};

/// A downloaded file: the name its sender gave, and its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub file_name: String,
    pub bytes: Vec<u8>,
}

/// Where one chunk stands.
pub(super) enum Chunk {
    Waiting,
    /// Its FGET is out with this DH key.
    Asked(KeyPair),
    Here,
}

pub struct MemDownload {
    pub(super) fd: FileDescription,
    /// The encrypted file, each chunk at its place once it is here; sized to `fd.size`, which
    /// `new` checked, at the first chunk.
    pub(super) fetched: Vec<u8>,
    /// Encrypted bytes here so far.
    pub(super) got: u64,
    /// Where each chunk starts in the encrypted file. Bounded by the description's chunks.
    pub(super) starts: Vec<u64>,
    /// Bounded by the description's chunks, as are `replica` and `tries`.
    pub(super) chunks: Vec<Chunk>,
    pub(super) replica: Vec<usize>,
    pub(super) tries: Vec<Tries>,
    /// The chunk `next_step` asked for, for `on_answer`.
    pub(super) solo: Option<usize>,
    pub(super) last: Option<XftpError>,
}

impl MemDownload {
    /// Refuses a description that is not a recipient's, is malformed, is a redirect, or promises more than `limit` bytes.
    pub fn new(fd: &FileDescription, limit: u64) -> Result<Self, XftpError> {
        super::download_finish::check(fd, limit)?;
        let n = fd.chunks.len();
        let starts = (fd.chunks.iter())
            .scan(0u64, |at, c| {
                let start = *at;
                *at += u64::from(c.chunk_size);
                Some(start)
            })
            .collect();
        Ok(Self {
            fd: fd.clone(),
            fetched: Vec::new(),
            got: 0,
            starts,
            chunks: (0..n).map(|_| Chunk::Waiting).collect(),
            replica: vec![0; n],
            tries: (0..n).map(|_| Tries::default()).collect(),
            solo: None,
            last: None,
        })
    }

    /// Encrypted bytes fetched and the total.
    #[must_use]
    pub fn progress(&self) -> (u64, u64) {
        (self.got, self.fd.size)
    }

    /// Whether every chunk is here, so `finish` gives the file.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.chunks.iter().all(|c| matches!(c, Chunk::Here))
    }

    /// The next FGET, or the file once every chunk is here and checked; one command at a time.
    pub fn next_step(&mut self) -> Result<Step<Fetched>, XftpError> {
        match self.next_call()? {
            Some((chunk, call)) => {
                self.solo = Some(chunk);
                Ok(Step::Call(call))
            }
            None => self.finish().map(Step::Done),
        }
    }

    /// The answer to the call `next_step` gave.
    pub fn on_answer(&mut self, answer: Answer) -> Result<(), XftpError> {
        let Some(chunk) = self.solo.take() else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        self.answer(chunk, answer)
    }

    /// The FGET of a chunk that is neither here nor asked for, with that chunk's index, or
    /// `None` when every chunk is here or asked for: several may be out at once, each answered
    /// with `answer`.
    ///
    /// # Errors
    /// Every replica of the chunk failed, or a replica's key is malformed.
    pub fn next_call(&mut self) -> Result<Option<(usize, Box<Call>)>, XftpError> {
        self.next_call_preferring(|_| false)
    }

    /// [`next_call`](Self::next_call), for a chunk whose replica is on a server `warm` says
    /// first: one a connection is open to, so its FGET needs no new one.
    ///
    /// # Errors
    /// As `next_call`.
    pub fn next_call_preferring(
        &mut self,
        warm: impl Fn(&XftpServer) -> bool,
    ) -> Result<Option<(usize, Box<Call>)>, XftpError> {
        let waiting = |(_, c): &(usize, &Chunk)| matches!(c, Chunk::Waiting);
        let on_warm = |(i, _): &(usize, &Chunk)| {
            let replica = self.fd.chunks[*i].replicas.get(self.replica[*i]);
            replica.is_some_and(|r| warm(&r.server))
        };
        let mut open = self.chunks.iter().enumerate().filter(waiting);
        let Some(i) = (open.clone().find(on_warm).or_else(|| open.next())).map(|(i, _)| i) else {
            return Ok(None);
        };
        let chunk = &self.fd.chunks[i];
        let Some(r) = chunk.replicas.get(self.replica[i]) else {
            let why = XftpError::Description(format!("chunk {} has no replicas", chunk.chunk_no));
            return Err(self.last.take().unwrap_or(why));
        };
        let key = PrivateKey::from_der(&r.replica_key)
            .map_err(|_| XftpError::Description("bad replica key".into()))?;
        let dh = KeyPair::generate(Alg::X25519)?;
        let call = Call {
            server: r.server.clone(),
            key: Some(key),
            entity: r.replica_id.clone(),
            cmd: Command::Get {
                rcv_dh_key: dh.public.clone(),
            },
            file: Vec::new(),
            max_file: fetched_len(chunk.chunk_size)?,
        };
        self.chunks[i] = Chunk::Asked(dh);
        Ok(Some((i, Box::new(call))))
    }

    /// The answer to chunk `i`'s FGET. A chunk that fails its checks, or a replica that keeps
    /// failing, is asked for again, elsewhere; a cancel ends the download.
    pub fn answer(&mut self, i: usize, answer: Answer) -> Result<(), XftpError> {
        let Some(Chunk::Asked(dh)) = self
            .chunks
            .get_mut(i)
            .map(|c| std::mem::replace(c, Chunk::Waiting))
        else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        let chunk = &self.fd.chunks[i];
        let opened = answer.and_then(|(response, body)| {
            open_fetched(&dh.private, response, body, chunk.chunk_size, &chunk.digest)
        });
        match opened {
            Ok(bytes) => self.place(i, &bytes)?,
            Err(XftpError::Cancelled) => return Err(XftpError::Cancelled),
            Err(e) if self.tries[i].again(&e) => {}
            Err(e) => {
                self.replica[i] += 1;
                self.tries[i].reset();
                self.last = Some(e);
            }
        }
        Ok(())
    }

    /// A checked chunk goes to its place in the encrypted file.
    fn place(&mut self, i: usize, bytes: &[u8]) -> Result<(), XftpError> {
        let start =
            usize::try_from(self.starts[i]).map_err(|_| XftpError::Mismatch("file size"))?;
        let end = start + bytes.len();
        if self.fetched.is_empty() {
            let size =
                usize::try_from(self.fd.size).map_err(|_| XftpError::Mismatch("file size"))?;
            self.fetched = vec![0; size];
        }
        let Some(slot) = self.fetched.get_mut(start..end) else {
            return Err(XftpError::Mismatch("file size"));
        };
        slot.copy_from_slice(bytes);
        self.got += bytes.len() as u64;
        self.chunks[i] = Chunk::Here;
        self.tries[i].reset();
        Ok(())
    }
}
