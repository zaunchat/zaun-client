//! More recipients for a file already up: `FADD` on each chunk with its sender key, then one new recipient description each (Agent.hs `addFileRecipients` as `createChunk` uses it).
use std::sync::atomic::AtomicBool;

use crate::crypto::{Alg, KeyPair, PrivateKey, PublicKey};
use crate::h2::Progress;
use crate::smp::{Clock, SystemClock};

use super::client::{ClientConfig, Ctl};
use super::config::{ATTEMPTS, MAX_ADDED};
use super::description::{ChunkReplica, FileDescription, Party};
use super::error::XftpError;
use super::pool::Pool;

/// Adds `count` recipients (1 to [`MAX_ADDED`]) to every chunk of the file `sender` describes
/// and returns their descriptions, one per recipient. Nothing is uploaded again. A file the
/// servers dropped answers `XftpError::Server(NoFile | Auth)`.
pub fn add_recipients(
    sender: &FileDescription,
    count: usize,
    cancel: &AtomicBool,
) -> Result<Vec<FileDescription>, XftpError> {
    if sender.party != Party::Sender {
        return Err(XftpError::Description(
            "a sender description is needed to add recipients".into(),
        ));
    }
    if count == 0 || count > MAX_ADDED {
        return Err(XftpError::Description("recipients to add: 1 to 200".into()));
    }
    let clock = SystemClock::new();
    let mut pool = Pool::new(ClientConfig::default());
    let mut per_chunk = Vec::with_capacity(sender.chunks.len());
    for chunk in &sender.chunks {
        let r = chunk
            .replicas
            .first()
            .ok_or(XftpError::Description("a chunk without a replica".into()))?;
        let key = PrivateKey::from_der(&r.replica_key)
            .map_err(|_| XftpError::Description("bad replica key".into()))?;
        let pairs = (0..count)
            .map(|_| KeyPair::generate(Alg::Ed25519))
            .collect::<Result<Vec<_>, _>>()?;
        let publics: Vec<PublicKey> = pairs.iter().map(|p| p.public.clone()).collect();
        let ids = pool.run(&r.server, cancel, ATTEMPTS, |c| {
            let mut ignore = |_: Progress| {};
            let mut ctl = Ctl {
                cancel,
                clock: &clock as &dyn Clock,
                on_progress: &mut ignore,
            };
            c.add_recipients(&key, &r.replica_id, &publics, &mut ctl)
        })?;
        let replicas = ids
            .into_iter()
            .zip(&pairs)
            .map(|(id, k)| ChunkReplica {
                server: r.server.clone(),
                replica_id: id,
                replica_key: k.private.to_der().to_vec(),
            })
            .collect();
        per_chunk.push(replicas);
    }
    Ok(recipient_descriptions(sender, per_chunk))
}

/// Recipient `n`'s description: the sender's, with each chunk's replica swapped for
/// recipient `n`'s on that chunk. `per_chunk[c][n]` is chunk `c`'s replica for recipient `n`.
pub(super) fn recipient_descriptions(
    sender: &FileDescription,
    per_chunk: Vec<Vec<ChunkReplica>>,
) -> Vec<FileDescription> {
    let count = per_chunk.iter().map(Vec::len).min().unwrap_or(0);
    let mut columns: Vec<_> = per_chunk.into_iter().map(Vec::into_iter).collect();
    (0..count)
        .map(|_| {
            let mut fd = sender.clone();
            fd.party = Party::Recipient;
            for (chunk, column) in fd.chunks.iter_mut().zip(columns.iter_mut()) {
                chunk.replicas = column.next().into_iter().collect();
            }
            fd
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xftp::description::FileChunk;

    fn replica(id: &[u8]) -> ChunkReplica {
        ChunkReplica {
            server: "xftp://da1aH3nOT-9G8lV7bWamhxpDYdJ1xmW7j3JpGaDR5Ug=@files.example:5443"
                .parse()
                .unwrap(),
            replica_id: id.to_vec(),
            replica_key: id.repeat(3),
        }
    }

    fn sender() -> FileDescription {
        let chunk = |n: u32, id: &[u8]| FileChunk {
            chunk_no: n,
            chunk_size: 65536,
            digest: vec![n as u8; 32],
            replicas: vec![replica(id)],
        };
        FileDescription {
            party: Party::Sender,
            size: 131_072,
            digest: vec![1; 64],
            key: vec![2; 32],
            nonce: vec![3; 24],
            chunk_size: 65536,
            chunks: vec![chunk(1, b"s1"), chunk(2, b"s2")],
            redirect: None,
        }
    }

    #[test]
    fn each_added_recipient_gets_its_own_replica_of_every_chunk_and_the_files_keys() {
        let s = sender();
        let per_chunk = vec![
            vec![replica(b"a1"), replica(b"b1")],
            vec![replica(b"a2"), replica(b"b2")],
        ];
        let rs = recipient_descriptions(&s, per_chunk);
        assert_eq!(rs.len(), 2);
        for (r, who) in rs.iter().zip(*b"ab") {
            assert_eq!(r.party, Party::Recipient);
            assert_eq!((&r.key, &r.nonce, &r.digest), (&s.key, &s.nonce, &s.digest));
            let ids: Vec<_> = r
                .chunks
                .iter()
                .map(|c| c.replicas[0].replica_id.clone())
                .collect();
            assert_eq!(ids, [vec![who, b'1'], vec![who, b'2']]);
            assert!(r.chunks.iter().all(|c| c.replicas.len() == 1));
        }
    }

    #[test]
    fn adding_recipients_refuses_a_recipient_description_and_a_bad_count() {
        let flag = AtomicBool::new(false);
        let mut r = sender();
        r.party = Party::Recipient;
        assert!(matches!(
            add_recipients(&r, 1, &flag),
            Err(XftpError::Description(_))
        ));
        let s = sender();
        assert!(matches!(
            add_recipients(&s, 0, &flag),
            Err(XftpError::Description(_))
        ));
        let over = MAX_ADDED + 1;
        assert!(matches!(
            add_recipients(&s, over, &flag),
            Err(XftpError::Description(_))
        ));
    }
}
