//! The thread that owns every community session: SimpleX events in, frames out, timers, cache.

mod answers;
mod connect;
mod files;
mod inbound;
mod moves;
mod restore;
mod run;
mod state;

pub(crate) use run::spawn;
pub(crate) use state::{Request, SendFn, Shared};
