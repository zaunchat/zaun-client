//! Typed calls for the common commands; [`Client::command`](crate::Client::command) sends any.

#[cfg(not(target_arch = "wasm32"))]
mod attachments;
#[cfg(not(target_arch = "wasm32"))]
mod fingerprint;
#[cfg(not(target_arch = "wasm32"))]
mod members;
#[cfg(not(target_arch = "wasm32"))]
mod messages;
mod moves;
#[cfg(not(target_arch = "wasm32"))]
mod structure;
#[cfg(not(target_arch = "wasm32"))]
mod typing;

pub use moves::HandOff;
