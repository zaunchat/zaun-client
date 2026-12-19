//! Encrypted channels (zaun-community specification §8.18, ADR-0023), the member's side.
//!
//! A channel with `encrypted: true` has an MLS group of the members who may view it. The host
//! orders commits and stores what members seal; it never holds a key. [`Groups`] is this
//! member's MLS state in one community; the driver saves it after every change, sends the
//! commits the host's roster asks for, joins from welcomes, and seals and opens messages.

mod groups;
#[cfg(not(target_arch = "wasm32"))]
mod handle;
mod own;
#[cfg(test)]
mod own_tests;
mod shared;
#[cfg(test)]
mod tests;

pub use groups::{Applied, E2eeError, Groups};
pub use own::{Opened, SENT_KEPT, Sent};
pub use shared::{PLAIN_KEPT, Plain, Shared, State};
