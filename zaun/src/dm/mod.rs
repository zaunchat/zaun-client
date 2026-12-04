//! Direct messages: private channels between one bot and one member, relayed by the host.

mod detect;
mod named;
mod settle;
mod snapshot;
#[cfg(test)]
mod tests;
mod wire;

pub(crate) use detect::{in_dm, observe};
pub(crate) use named::named;
pub(crate) use settle::settle;
pub(crate) use snapshot::split;
pub use wire::{DmChannel, DmSettings};
pub(crate) use wire::{DmChannels, DmClose, DmList, DmOpen, SettingsGet, SettingsUpdate};
