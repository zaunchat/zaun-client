//! A stream's transfers: the next FGET for the chunk `pick` chose, and its answer checked against the chunk's digest before anything uses it (Agent.hs `downloadFileChunk`).
use crate::crypto::{Alg, KeyPair, PrivateKey};

use super::super::chunk_open::{fetched_len, open_fetched};
use super::super::commands::Command;
use super::super::error::XftpError;
use super::super::mem::{Answer, Call};
use super::machine::{InHand, MemStream};

impl MemStream {
    /// The next FGET with its chunk's index, or `None` while nothing more needs fetching. Several
    /// may be out at once (never two for one chunk), each answered with `on_answer`.
    ///
    /// # Errors
    /// Every replica of a needed chunk failed, or a replica's key is malformed.
    pub fn next_call(&mut self) -> Result<Option<(usize, Box<Call>)>, XftpError> {
        if self.failed.is_some() {
            return Ok(None);
        }
        let Some((chunk, pass)) = self.pick() else {
            return Ok(None);
        };
        let c = &self.fd.chunks[chunk];
        let Some(r) = c.replicas.get(self.replica[chunk]) else {
            let why = XftpError::Description(format!("chunk {} has no replicas", c.chunk_no));
            let e = self.last.take().unwrap_or(why);
            self.fail(&e);
            return Err(e);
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
            max_file: fetched_len(c.chunk_size)?,
        };
        self.in_hand.insert(chunk, InHand { dh, pass });
        Ok(Some((chunk, Box::new(call))))
    }

    /// A chunk that fails its checks, or a replica that keeps failing, is tried elsewhere.
    ///
    /// # Errors
    /// No command was in hand, the transfer was cancelled, or chunk 0 or the whole file failed
    /// its checks.
    pub fn on_answer(&mut self, chunk: usize, answer: Answer) -> Result<(), XftpError> {
        let Some(h) = self.in_hand.remove(&chunk) else {
            return Err(XftpError::Unexpected("an answer with no command in hand"));
        };
        let c = &self.fd.chunks[chunk];
        let opened = answer.and_then(|(response, body)| {
            open_fetched(&h.dh.private, response, body, c.chunk_size, &c.digest)
        });
        match opened {
            Ok(bytes) => {
                self.tries[chunk].reset();
                self.fetched += bytes.len() as u64;
                self.arrived(chunk, bytes, h.pass)?;
            }
            Err(XftpError::Cancelled) => return Err(XftpError::Cancelled),
            Err(e) if self.tries[chunk].again(&e) => {}
            Err(e) => {
                self.replica[chunk] += 1;
                self.tries[chunk].reset();
                self.last = Some(e);
            }
        }
        Ok(())
    }
}
