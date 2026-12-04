//! What a member's client hears about its own interactions, addressed to it alone.

use zaun_community_protocol::command::object::{Choice, Component, Message as Posted};
use zaun_community_protocol::event::{EphemeralOp, FailReason};
use zaun_community_protocol::ids::InteractionId;

use crate::objects::{Channel, Community};

/// A bot's ephemeral reply (`EPHEMERAL`): only this member sees it, nothing stores it, and it
/// lives as long as the interaction (15 minutes). Key it by its message's `message_id`.
#[derive(Debug, Clone)]
pub struct EphemeralReply {
    /// Where the interaction happened.
    pub channel: Option<Channel>,
    /// The interaction it answers.
    pub interaction: InteractionId,
    /// Created, updated or deleted.
    pub op: EphemeralOp,
    /// The message (absent when deleted).
    pub message: Option<Box<Posted>>,
}

/// A bot asks this member to fill in a modal; submit it with
/// [`Channel::submit_modal`](crate::Channel::submit_modal) and `interaction` as the modal id.
#[derive(Debug, Clone)]
pub struct ModalOpen {
    /// Where the interaction happened.
    pub channel: Option<Channel>,
    /// The interaction that opened it.
    pub interaction: InteractionId,
    /// The modal's `custom_id`.
    pub custom_id: String,
    /// Its title.
    pub title: String,
    /// Labels and text displays.
    pub components: Vec<Component>,
}

/// A bot's suggestions for the option this member is typing.
#[derive(Debug, Clone)]
pub struct Suggestions {
    /// The community.
    pub community: Community,
    /// Where the interaction happened.
    pub channel: Option<Channel>,
    /// The autocomplete interaction.
    pub interaction: InteractionId,
    /// Up to 25.
    pub choices: Vec<Choice>,
}

/// An interaction that got no answer (the bot timed out, failed or is not running).
#[derive(Debug, Clone)]
pub struct InteractionFailure {
    /// Where the interaction happened.
    pub channel: Option<Channel>,
    /// The interaction.
    pub interaction: InteractionId,
    /// Why.
    pub reason: FailReason,
}
