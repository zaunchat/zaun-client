//! Typed calls for the common commands; [`Client::command`](crate::Client::command) sends any.

#[cfg(not(target_arch = "wasm32"))]
mod attachments;
#[cfg(not(target_arch = "wasm32"))]
mod automod;
#[cfg(not(target_arch = "wasm32"))]
mod avatar;
#[cfg(not(target_arch = "wasm32"))]
mod bitrate;
// DM: direct messages with bots.
#[cfg(not(target_arch = "wasm32"))]
mod dm;
#[cfg(not(target_arch = "wasm32"))]
mod dm_objects;
// Direct messages between people (ADR-0025).
#[cfg(not(target_arch = "wasm32"))]
mod dm_requests;
#[cfg(not(target_arch = "wasm32"))]
mod expression_fetch;
#[cfg(not(target_arch = "wasm32"))]
mod expression_upload;
#[cfg(not(target_arch = "wasm32"))]
mod expressions;
#[cfg(not(target_arch = "wasm32"))]
mod fingerprint;
#[cfg(not(target_arch = "wasm32"))]
mod members;
#[cfg(not(target_arch = "wasm32"))]
mod members_lazy;
#[cfg(not(target_arch = "wasm32"))]
mod messages;
mod moves;
#[cfg(not(target_arch = "wasm32"))]
mod owner;
#[cfg(not(target_arch = "wasm32"))]
mod profile;
#[cfg(not(target_arch = "wasm32"))]
pub use profile::BANNER_FOCUS_DEFAULT;
#[cfg(not(target_arch = "wasm32"))]
mod pins;
#[cfg(not(target_arch = "wasm32"))]
mod presence;
#[cfg(not(target_arch = "wasm32"))]
mod structure;
#[cfg(not(target_arch = "wasm32"))]
mod typing;
#[cfg(not(target_arch = "wasm32"))]
mod upload;

pub use moves::HandOff;
#[cfg(not(target_arch = "wasm32"))]
pub use pins::{PinnedMessage, PinsPage};
