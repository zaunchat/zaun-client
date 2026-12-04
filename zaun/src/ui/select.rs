//! Selects (types 3, 5–8) and action rows (type 1).

use zaun_community_protocol::command::object::{
    ActionRow as Row, Component, EntitySelect, SelectOption, StringSelect,
};

use super::Button;

/// What an entity select offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    /// Members (type 5).
    User,
    /// Roles (type 6).
    Role,
    /// Members and roles (type 7).
    Mentionable,
    /// Channels (type 8).
    Channel,
}

/// A select menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select(pub(crate) Component);

impl Select {
    /// Choices of `(label, value)`.
    #[must_use]
    pub fn strings(custom_id: impl Into<String>, options: &[(&str, &str)]) -> Self {
        let options = options
            .iter()
            .map(|(label, value)| SelectOption {
                label: (*label).to_owned(),
                value: (*value).to_owned(),
                description: None,
                emoji: None,
                default: false,
            })
            .collect();
        Self(Component::StringSelect(StringSelect {
            id: None,
            custom_id: custom_id.into(),
            options,
            placeholder: None,
            min_values: None,
            max_values: None,
            required: None,
            disabled: false,
        }))
    }

    /// Members, roles or channels.
    #[must_use]
    pub fn entities(kind: EntityKind, custom_id: impl Into<String>) -> Self {
        let s = EntitySelect {
            id: None,
            custom_id: custom_id.into(),
            placeholder: None,
            min_values: None,
            max_values: None,
            default_values: Vec::new(),
            channel_types: Vec::new(),
            required: None,
            disabled: false,
        };
        Self(match kind {
            EntityKind::User => Component::UserSelect(s),
            EntityKind::Role => Component::RoleSelect(s),
            EntityKind::Mentionable => Component::MentionableSelect(s),
            EntityKind::Channel => Component::ChannelSelect(s),
        })
    }

    /// The text shown before a choice.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        let text = Some(text.into());
        match &mut self.0 {
            Component::StringSelect(s) => s.placeholder = text,
            Component::UserSelect(s)
            | Component::RoleSelect(s)
            | Component::MentionableSelect(s)
            | Component::ChannelSelect(s) => s.placeholder = text,
            _ => {}
        }
        self
    }

    /// How many may be chosen.
    #[must_use]
    pub fn range(mut self, min: u32, max: u32) -> Self {
        match &mut self.0 {
            Component::StringSelect(s) => (s.min_values, s.max_values) = (Some(min), Some(max)),
            Component::UserSelect(s)
            | Component::RoleSelect(s)
            | Component::MentionableSelect(s)
            | Component::ChannelSelect(s) => (s.min_values, s.max_values) = (Some(min), Some(max)),
            _ => {}
        }
        self
    }

    /// The component.
    #[must_use]
    pub fn build(self) -> Component {
        self.0
    }
}

/// A row of up to five buttons, or one select.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionRow(Vec<Component>);

impl ActionRow {
    /// An empty row.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A row of buttons.
    #[must_use]
    pub fn buttons(buttons: impl IntoIterator<Item = Button>) -> Self {
        Self(buttons.into_iter().map(Button::build).collect())
    }

    /// A row holding one select.
    #[must_use]
    pub fn select(select: Select) -> Self {
        Self(vec![select.build()])
    }

    /// Adds a button.
    #[must_use]
    pub fn button(mut self, button: Button) -> Self {
        self.0.push(button.build());
        self
    }

    /// The component.
    #[must_use]
    pub fn build(self) -> Component {
        Component::ActionRow(Row {
            id: None,
            components: self.0,
        })
    }
}
