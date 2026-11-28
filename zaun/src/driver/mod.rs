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

#[cfg(target_arch = "wasm32")]
pub(crate) use run::Driver;
pub(crate) use run::Shares;
#[cfg(target_arch = "wasm32")]
pub(crate) use run::TICK;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use run::spawn;
pub(crate) use state::{Request, SendFn, Shared};
