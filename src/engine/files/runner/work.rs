//! The transfer a job runs: an in-memory upload or download, behind one face that may have several commands out.
use std::path::PathBuf;

use super::super::stream::FileStream;
use crate::h2::Progress;
use crate::xftp::XftpServer;
use crate::xftp::{
    Answer, BLOCK_SIZE, Call, Fetched, MemDownload, MemStream, MemUpload, Uploaded, XftpError,
};

/// Commands a transfer has out at once, each for its own chunk on its own connection: one
/// connection moves a chunk at what one TCP flow through the tunnel gets, far below what the
/// link takes, and chunks sit on different servers.
pub(super) const CHUNKS_AT_ONCE: usize = 3;

pub(super) enum Work {
    Upload {
        machine: Box<MemUpload>,
        /// A group's members, one description each; `None` for a friend's file.
        members: Option<usize>,
        /// The file JS handed over; it leaves memory when the upload ends.
        source: PathBuf,
    },
    Download(Box<MemDownload>),
    /// Read while it downloads; it never finishes by itself, only when closed or failed.
    Stream {
        stream: FileStream,
        /// The engine heard the whole-file verdict.
        told: bool,
    },
}

pub(super) enum Out {
    Uploaded(Uploaded),
    Fetched(Fetched),
}

/// What a job does next.
pub(super) enum Next {
    /// A command, answered under its slot.
    Call(usize, Box<Call>),
    Done(Out),
    /// Nothing more until an answer comes, or a read asks.
    Wait,
}

impl Work {
    /// Commands this work may have out at once.
    pub(super) const fn lanes(&self) -> usize {
        CHUNKS_AT_ONCE
    }

    /// The next command, the result, or a wait; `out` commands are out now. A download asks
    /// first for a chunk on a server `warm` says a connection is kept to.
    pub(super) fn next(
        &mut self,
        out: usize,
        warm: impl Fn(&XftpServer) -> bool,
    ) -> Result<Next, XftpError> {
        Ok(match self {
            Self::Upload { machine, .. } => match machine.next_call()? {
                Some((slot, c)) => Next::Call(slot, c),
                None if out == 0 && machine.complete() => {
                    Next::Done(Out::Uploaded(machine.finish()?))
                }
                None => Next::Wait,
            },
            Self::Download(machine) => match machine.next_call_preferring(warm)? {
                Some((slot, c)) => Next::Call(slot, c),
                None if out == 0 && machine.complete() => {
                    Next::Done(Out::Fetched(machine.finish()?))
                }
                None => Next::Wait,
            },
            Self::Stream { stream, .. } => match stream.with(MemStream::next_call)? {
                Some((slot, c)) => Next::Call(slot, c),
                None => Next::Wait,
            },
        })
    }

    pub(super) fn on_answer(&mut self, slot: usize, answer: Answer) -> Result<(), XftpError> {
        match self {
            Self::Upload { machine, .. } => machine.answer(slot, answer),
            Self::Download(machine) => machine.answer(slot, answer),
            Self::Stream { stream, .. } => stream.with(|m| m.on_answer(slot, answer)),
        }
    }

    /// Encrypted bytes moved and the total, counting what the commands out have moved.
    pub(super) fn progress(&self, in_flight: &[Progress]) -> (u64, u64) {
        let past_block = |n: usize| n.saturating_sub(BLOCK_SIZE) as u64;
        let received = || {
            in_flight
                .iter()
                .map(|p| past_block(p.received))
                .sum::<u64>()
        };
        match self {
            Self::Upload { machine, .. } => {
                let (done, total) = (machine.done(), machine.total());
                // A command's block is not the chunk's: only an FPUT's bytes past it count.
                let sent = in_flight.iter().map(|p| past_block(p.sent)).sum::<u64>();
                if sent == 0 {
                    return (done, total);
                }
                // The whole file counts only once the server took its last chunk.
                ((done + sent).min(total.saturating_sub(1)), total)
            }
            Self::Download(machine) => {
                let (done, total) = machine.progress();
                (done + received(), total)
            }
            Self::Stream { stream, .. } => {
                let (done, total) = stream.progress();
                (done + received(), total)
            }
        }
    }
}
