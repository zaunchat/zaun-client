//! What arrives from the agent: the handshake, messages and their `x.*` events, delivery, relays.

mod agent;
mod conn_event;
mod contact;
mod decrypt_error;
mod delivery;
mod handshake;
mod integrity;
mod message;
mod net;
mod peer_range;
mod pq;
pub(crate) mod self_repair;
mod sync;
mod x_msg;
mod x_react;

pub(crate) use message::asks_receipt;
pub use self_repair::Repairs;
