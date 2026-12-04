//! Application commands for `set_commands` (§8.14).

use std::collections::BTreeMap;

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::command::object::{
    ApplicationCommand, Choice, ChoiceValue, CommandOption, CommandType, OptionType,
};

/// A slash, user or message command.
#[derive(Debug, Clone)]
pub struct CommandBuilder(ApplicationCommand);

impl CommandBuilder {
    fn new(kind: CommandType, name: &str, description: &str) -> Self {
        Self(ApplicationCommand {
            command_id: None,
            bot_id: None,
            kind,
            name: name.to_owned(),
            name_localizations: BTreeMap::new(),
            description: description.to_owned(),
            description_localizations: BTreeMap::new(),
            options: Vec::new(),
            default_member_permissions: None,
        })
    }

    /// `/name`, lower case.
    #[must_use]
    pub fn slash(name: &str, description: &str) -> Self {
        Self::new(CommandType::ChatInput, name, description)
    }

    /// An entry in a member's menu.
    #[must_use]
    pub fn user(name: &str) -> Self {
        Self::new(CommandType::User, name, "")
    }

    /// An entry in a message's menu.
    #[must_use]
    pub fn message(name: &str) -> Self {
        Self::new(CommandType::Message, name, "")
    }

    /// Adds an option (slash commands).
    #[must_use]
    pub fn option(mut self, option: OptionBuilder) -> Self {
        self.0.options.push(option.0);
        self
    }

    /// Bits the invoker needs; empty means the owner only.
    #[must_use]
    pub const fn permissions(mut self, bits: Permissions) -> Self {
        self.0.default_member_permissions = Some(bits);
        self
    }

    /// The command.
    #[must_use]
    pub fn build(self) -> ApplicationCommand {
        self.0
    }
}

/// An option of a slash command.
#[derive(Debug, Clone)]
pub struct OptionBuilder(CommandOption);

impl OptionBuilder {
    /// An option of `kind`.
    #[must_use]
    pub fn new(kind: OptionType, name: &str, description: &str) -> Self {
        Self(CommandOption {
            kind,
            name: name.to_owned(),
            name_localizations: BTreeMap::new(),
            description: description.to_owned(),
            description_localizations: BTreeMap::new(),
            required: false,
            choices: Vec::new(),
            options: Vec::new(),
            channel_types: Vec::new(),
            min_value: None,
            max_value: None,
            min_length: None,
            max_length: None,
            autocomplete: false,
        })
    }

    /// Text.
    #[must_use]
    pub fn string(name: &str, description: &str) -> Self {
        Self::new(OptionType::String, name, description)
    }

    /// A whole number.
    #[must_use]
    pub fn integer(name: &str, description: &str) -> Self {
        Self::new(OptionType::Integer, name, description)
    }

    /// A member.
    #[must_use]
    pub fn user(name: &str, description: &str) -> Self {
        Self::new(OptionType::User, name, description)
    }

    /// Must be given.
    #[must_use]
    pub const fn required(mut self) -> Self {
        self.0.required = true;
        self
    }

    /// The bot suggests values as the member types.
    #[must_use]
    pub const fn autocomplete(mut self) -> Self {
        self.0.autocomplete = true;
        self
    }

    /// A fixed string choice.
    #[must_use]
    pub fn choice(mut self, name: &str, value: &str) -> Self {
        self.0.choices.push(Choice {
            name: name.to_owned(),
            name_localizations: BTreeMap::new(),
            value: ChoiceValue::String(value.to_owned()),
        });
        self
    }
}
