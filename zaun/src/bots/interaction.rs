//! An interaction delivered to this client as a bot (`interaction.created`), and its answers.

use zaun_community_protocol::command::interaction::{
    Followup, OriginalDelete, OriginalEdit, Replied, Respond,
};
use zaun_community_protocol::command::object::{
    Interaction as Data, InteractionData, InteractionType, MessageBody, OptionValue,
};
use zaun_community_protocol::ids::InteractionId;

use super::Response;
use crate::error::Result;
use crate::objects::{Channel, Community, Member};

/// Someone used one of this bot's commands, components or modals. Answer within 3 s
/// ([`respond`](Self::respond), or [`Response::defer`] first); follow-ups and edits work for
/// 15 minutes.
#[derive(Debug, Clone)]
pub struct Interaction {
    pub(crate) community: Community,
    pub(crate) data: Box<Data>,
}

impl Interaction {
    /// Its id.
    #[must_use]
    pub fn id(&self) -> InteractionId {
        self.data.interaction_id
    }

    /// Command, component, autocomplete or modal submit.
    #[must_use]
    pub fn kind(&self) -> InteractionType {
        self.data.kind
    }

    /// Everything the host sent.
    #[must_use]
    pub fn data(&self) -> &Data {
        &self.data
    }

    /// The channel it happened in.
    #[must_use]
    pub fn channel(&self) -> Channel {
        self.community.channel(self.data.channel_id)
    }

    /// Who used it.
    #[must_use]
    pub fn member(&self) -> Member {
        self.community.member(self.data.member.member_id)
    }

    /// The command's name, for a command or autocomplete.
    #[must_use]
    pub fn command_name(&self) -> Option<&str> {
        match &self.data.data {
            InteractionData::Command { name, .. } => Some(name),
            InteractionData::Component { .. } | InteractionData::Modal { .. } => None,
        }
    }

    /// The options given, for a command or autocomplete.
    #[must_use]
    pub fn options(&self) -> &[OptionValue] {
        match &self.data.data {
            InteractionData::Command { options, .. } => options,
            InteractionData::Component { .. } | InteractionData::Modal { .. } => &[],
        }
    }

    /// The clicked component's or submitted modal's `custom_id`.
    #[must_use]
    pub fn custom_id(&self) -> Option<&str> {
        match &self.data.data {
            InteractionData::Component { custom_id, .. }
            | InteractionData::Modal { custom_id, .. } => Some(custom_id),
            InteractionData::Command { .. } => None,
        }
    }

    /// A submitted modal input's text (`value`) by `custom_id`.
    #[must_use]
    pub fn field(&self, custom_id: &str) -> Option<&str> {
        match &self.data.data {
            InteractionData::Modal { components, .. } => components
                .iter()
                .find(|c| c.custom_id == custom_id)
                .and_then(|c| c.value.as_deref()),
            InteractionData::Command { .. } | InteractionData::Component { .. } => None,
        }
    }

    /// Answers it (once, within 3 s).
    ///
    /// # Errors
    /// The host refused (too late, answered already, a body it does not accept).
    pub fn respond(&self, response: Response) -> Result<Replied> {
        let body = Respond {
            interaction_id: self.id(),
            kind: response.kind,
            data: response.data,
        };
        self.community.client.command(self.community.id, None, body)
    }

    /// Answers with a text message in the channel.
    ///
    /// # Errors
    /// As [`respond`](Self::respond).
    pub fn reply(&self, content: impl Into<String>) -> Result<Replied> {
        self.respond(Response::text(content))
    }

    /// Answers with a message only the invoker sees.
    ///
    /// # Errors
    /// As [`respond`](Self::respond).
    pub fn reply_ephemeral(&self, content: impl Into<String>) -> Result<Replied> {
        self.respond(Response::ephemeral(super::respond::text(content)))
    }

    /// Another message after the answer (up to 10, within 15 minutes).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn followup(&self, body: MessageBody) -> Result<Replied> {
        let body = Followup {
            interaction_id: self.id(),
            body,
        };
        self.community.client.command(self.community.id, None, body)
    }

    /// Edits the answer (ends a deferred "thinking…"); absent fields stay.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn edit_original(&self, body: MessageBody) -> Result<()> {
        let body = OriginalEdit {
            interaction_id: self.id(),
            body,
        };
        self.community
            .client
            .command(self.community.id, None, body)
            .map(|_| ())
    }

    /// Deletes the answer.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn delete_original(&self) -> Result<()> {
        let body = OriginalDelete {
            interaction_id: self.id(),
        };
        self.community
            .client
            .command(self.community.id, None, body)
            .map(|_| ())
    }
}
