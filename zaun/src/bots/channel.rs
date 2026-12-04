//! Using bots from a channel: slash, user and message commands, modal submissions and
//! autocomplete (§8.14). Answers arrive as events.

use zaun_community_protocol::command::interaction::{Create, CreateData};
use zaun_community_protocol::command::object::{InteractionType, OptionValue, SubmittedInput};
use zaun_community_protocol::ids::{CommandId, InteractionId};

use crate::error::Result;
use crate::objects::Channel;

impl Channel {
    fn interact(&self, kind: InteractionType, data: CreateData) -> Result<InteractionId> {
        let created: zaun_community_protocol::command::interaction::Created = self
            .community
            .client
            .command(self.community.id, Some(self.id), Create { kind, data })?;
        Ok(created.interaction_id)
    }

    /// Runs a bot command here. `target` is the member (user command) or message (message
    /// command) acted on, base64url. The bot's answer arrives as an event.
    ///
    /// # Errors
    /// The host refused (no `USE_APPLICATION_COMMANDS`, bad options) or did not answer.
    pub fn invoke_command(
        &self,
        command: CommandId,
        options: Vec<OptionValue>,
        target: Option<String>,
    ) -> Result<InteractionId> {
        let data = CreateData::Command {
            command_id: command,
            options,
            target_id: target,
        };
        self.interact(InteractionType::ApplicationCommand, data)
    }

    /// Asks the bot for suggestions for the option marked `focused`; they arrive as
    /// [`Event::Autocomplete`](crate::Event::Autocomplete).
    ///
    /// # Errors
    /// As [`invoke_command`](Self::invoke_command).
    pub fn autocomplete(
        &self,
        command: CommandId,
        options: Vec<OptionValue>,
    ) -> Result<InteractionId> {
        let data = CreateData::Command {
            command_id: command,
            options,
            target_id: None,
        };
        self.interact(InteractionType::Autocomplete, data)
    }

    /// Submits a modal a bot opened ([`Event::ModalOpen`](crate::Event::ModalOpen)): `modal`
    /// is the interaction that opened it.
    ///
    /// # Errors
    /// The host refused (a required field missing, too late, submitted already).
    pub fn submit_modal(
        &self,
        modal: InteractionId,
        custom_id: &str,
        components: Vec<SubmittedInput>,
    ) -> Result<InteractionId> {
        let data = CreateData::Modal {
            modal_id: modal,
            custom_id: custom_id.to_owned(),
            components,
        };
        self.interact(InteractionType::ModalSubmit, data)
    }
}
