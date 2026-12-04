//! Modals (§8.14): labels around inputs, and text.
#![allow(
    clippy::new_ret_no_self,
    reason = "unit builders named as in the zaun-bot SDK; each `new` is the component itself"
)]

use zaun_community_protocol::command::object::{
    Checkbox as Box_, CheckboxGroup as Group, Component, FileUpload as Upload, Label,
    RadioGroup as Radio, SelectOption, TextInput as Input, TextInputStyle,
};

use super::Select;

fn options(list: &[(&str, &str)]) -> Vec<SelectOption> {
    list.iter()
        .map(|(label, value)| SelectOption {
            label: (*label).to_owned(),
            value: (*value).to_owned(),
            description: None,
            emoji: None,
            default: false,
        })
        .collect()
}

/// A text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextInput(Input);

impl TextInput {
    fn styled(custom_id: impl Into<String>, style: TextInputStyle) -> Self {
        Self(Input {
            id: None,
            custom_id: custom_id.into(),
            style,
            min_length: None,
            max_length: None,
            required: None,
            value: None,
            placeholder: None,
        })
    }

    /// One line.
    #[must_use]
    pub fn short(custom_id: impl Into<String>) -> Self {
        Self::styled(custom_id, TextInputStyle::Short)
    }

    /// Several lines.
    #[must_use]
    pub fn paragraph(custom_id: impl Into<String>) -> Self {
        Self::styled(custom_id, TextInputStyle::Paragraph)
    }

    /// Length bounds.
    #[must_use]
    pub const fn length(mut self, min: u32, max: u32) -> Self {
        (self.0.min_length, self.0.max_length) = (Some(min), Some(max));
        self
    }

    /// Whether it must be filled (default yes).
    #[must_use]
    pub const fn required(mut self, required: bool) -> Self {
        self.0.required = Some(required);
        self
    }

    /// Grey text shown while empty.
    #[must_use]
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.0.placeholder = Some(text.into());
        self
    }
}

/// One choice among options (type 21).
#[derive(Debug, Clone, Copy)]
pub struct RadioGroup;

impl RadioGroup {
    /// The input: 2–10 `(label, value)` options.
    #[must_use]
    pub fn new(custom_id: impl Into<String>, list: &[(&str, &str)]) -> Component {
        Component::RadioGroup(Radio {
            id: None,
            custom_id: custom_id.into(),
            options: options(list),
            required: None,
        })
    }
}

/// Several choices (type 22).
#[derive(Debug, Clone, Copy)]
pub struct CheckboxGroup;

impl CheckboxGroup {
    /// The input: 1–10 `(label, value)` options.
    #[must_use]
    pub fn new(custom_id: impl Into<String>, list: &[(&str, &str)]) -> Component {
        Component::CheckboxGroup(Group {
            id: None,
            custom_id: custom_id.into(),
            options: options(list),
            min_values: None,
            max_values: None,
            required: None,
        })
    }
}

/// One yes/no box (type 23); never required.
#[derive(Debug, Clone, Copy)]
pub struct Checkbox;

impl Checkbox {
    /// The input.
    #[must_use]
    pub fn new(custom_id: impl Into<String>) -> Component {
        Component::Checkbox(Box_ {
            id: None,
            custom_id: custom_id.into(),
            default: false,
        })
    }
}

/// Files the member uploads (type 19).
#[derive(Debug, Clone, Copy)]
pub struct FileUpload;

impl FileUpload {
    /// The input: up to `max` files.
    #[must_use]
    pub fn new(custom_id: impl Into<String>, max: u32) -> Component {
        Component::FileUpload(Upload {
            id: None,
            custom_id: custom_id.into(),
            min_values: None,
            max_values: Some(max),
            required: None,
        })
    }
}

/// A modal: up to five labelled inputs and texts.
#[derive(Debug, Clone)]
pub struct Modal {
    /// Its `custom_id`.
    pub custom_id: String,
    /// Its title.
    pub title: String,
    /// Its labels and texts.
    pub components: Vec<Component>,
}

impl Modal {
    /// An empty modal.
    #[must_use]
    pub fn new(custom_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            custom_id: custom_id.into(),
            title: title.into(),
            components: Vec::new(),
        }
    }

    /// Adds any input (radio, checkbox, file upload, …) under `label`.
    #[must_use]
    pub fn field(mut self, label: impl Into<String>, input: Component) -> Self {
        self.components.push(Component::Label(Label {
            id: None,
            label: label.into(),
            description: None,
            component: Box::new(input),
        }));
        self
    }

    /// Adds a text field under `label`.
    #[must_use]
    pub fn input(self, label: impl Into<String>, input: TextInput) -> Self {
        self.field(label, Component::TextInput(input.0))
    }

    /// Adds a select under `label`.
    #[must_use]
    pub fn select(self, label: impl Into<String>, select: Select) -> Self {
        self.field(label, select.build())
    }

    /// Adds markdown text.
    #[must_use]
    pub fn text(mut self, content: impl Into<String>) -> Self {
        self.components.push(super::TextDisplay::new(content));
        self
    }
}
