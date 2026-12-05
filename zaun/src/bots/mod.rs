//! Bots (specification §8.13, §8.14): commands, interactions, components and bot management.

mod channel;
mod community;
mod config;
mod events;
mod interaction;
mod message;
mod respond;
mod source;

pub use events::{EphemeralReply, InteractionFailure, ModalOpen, Suggestions};
pub use interaction::Interaction;
pub use respond::Response;
