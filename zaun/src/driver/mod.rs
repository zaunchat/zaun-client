//! The thread that owns every community session: SimpleX events in, frames out, timers, cache.

mod answers;
mod connect;
mod files;
mod inbound;
mod moves;
mod pins;
mod restore;
mod run;
mod state;

pub(crate) use run::{Shares, spawn};
pub(crate) use state::{Request, SendFn, Shared};
