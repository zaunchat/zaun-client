//! What goes through the command queue to the writer thread.
use crossbeam_channel::Sender;

use crate::smp::error::SmpError;
use crate::smp::responses::Response;

use crate::smp::flow::Request;

/// Where a command's answer goes: its own channel (`send`), or the event channel under the caller's tag (`send_tagged`).
#[derive(Debug, Clone)]
pub enum Reply {
    Channel(Sender<Result<Response, SmpError>>),
    Tagged(u64),
}

pub struct Outgoing {
    pub request: Request,
    pub reply: Reply,
    /// Commands handed over together with this one: they go out in the same write (one block when they fit).
    pub more: Vec<(Request, Reply)>,
}

impl Outgoing {
    /// This command and the ones queued with it, in order.
    pub fn all(self) -> impl Iterator<Item = (Request, Reply)> {
        std::iter::once((self.request, self.reply)).chain(self.more)
    }
}

pub enum Ctl {
    Close,
    /// Drop the session (if any) and dial again now.
    Wake,
    /// The reader of session `epoch` stopped.
    ReaderDone {
        epoch: u64,
        err: SmpError,
    },
}
