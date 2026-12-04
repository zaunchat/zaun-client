//! Direct messages: private channels between one bot and one member, relayed by the host.

mod detect;
mod settle;
#[cfg(test)]
mod tests;
mod wire;

pub(crate) use detect::{in_dm, observe};
pub(crate) use settle::settle;
pub(crate) use wire::DmChannels;
pub use wire::{DmChannel, DmSettings};
