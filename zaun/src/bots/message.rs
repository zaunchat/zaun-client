//! A bot message's components, flags and interaction, and clicking its components.

use zaun_community_protocol::command::interaction::CreateData;
use zaun_community_protocol::command::object::{
    Component, InteractionMetadata, InteractionType, flags,
};
use zaun_community_protocol::ids::InteractionId;

use crate::error::Result;
use crate::objects::Message;

impl Message {
    /// Its buttons, selects and layout (bots only).
    #[must_use]
    pub fn components(&self) -> &[Component] {
        &self.components
    }

    /// Its flags (`flags::*`).
    #[must_use]
    pub const fn flags(&self) -> u32 {
        self.flags
    }

    /// Whether a deferred bot reply is still "thinking…".
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.flags & flags::LOADING != 0
    }

    /// The interaction this bot reply answers.
    #[must_use]
    pub const fn interaction(&self) -> Option<&InteractionMetadata> {
        self.interaction.as_ref()
    }

    /// Clicks a button, or chooses `values` in a select, of this message.
    ///
    /// # Errors
    /// The host refused (no such enabled component, values out of bounds).
    pub fn click(&self, custom_id: &str, values: Vec<String>) -> Result<InteractionId> {
        let data = CreateData::Component {
            message_id: self.id,
            custom_id: custom_id.to_owned(),
            values,
        };
        let created: zaun_community_protocol::command::interaction::Created =
            self.channel.community.client.command(
                self.channel.community.id,
                Some(self.channel.id),
                zaun_community_protocol::command::interaction::Create {
                    kind: InteractionType::MessageComponent,
                    data,
                },
            )?;
        Ok(created.interaction_id)
    }
}
