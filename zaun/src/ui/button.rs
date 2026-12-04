//! A button (type 2).

use zaun_community_protocol::command::object::{Button as Data, ButtonStyle, Component};

/// A button: one that sends an interaction (`custom_id`), or a link the reader confirms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button(pub(crate) Data);

impl Button {
    fn styled(
        style: ButtonStyle,
        custom_id: Option<String>,
        url: Option<String>,
        label: String,
    ) -> Self {
        Self(Data {
            id: None,
            style,
            label: Some(label),
            emoji: None,
            custom_id,
            url,
            disabled: false,
        })
    }

    /// A blue button.
    #[must_use]
    pub fn primary(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::styled(
            ButtonStyle::Primary,
            Some(custom_id.into()),
            None,
            label.into(),
        )
    }

    /// A grey button.
    #[must_use]
    pub fn secondary(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::styled(
            ButtonStyle::Secondary,
            Some(custom_id.into()),
            None,
            label.into(),
        )
    }

    /// A green button.
    #[must_use]
    pub fn success(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::styled(
            ButtonStyle::Success,
            Some(custom_id.into()),
            None,
            label.into(),
        )
    }

    /// A red button.
    #[must_use]
    pub fn danger(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::styled(
            ButtonStyle::Danger,
            Some(custom_id.into()),
            None,
            label.into(),
        )
    }

    /// A link (`https://` only); readers confirm before it opens.
    #[must_use]
    pub fn link(url: impl Into<String>, label: impl Into<String>) -> Self {
        Self::styled(ButtonStyle::Link, None, Some(url.into()), label.into())
    }

    /// Adds a Unicode emoji.
    #[must_use]
    pub fn emoji(mut self, emoji: impl Into<String>) -> Self {
        self.0.emoji = Some(emoji.into());
        self
    }

    /// Shown but not clickable.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.0.disabled = disabled;
        self
    }

    /// The component.
    #[must_use]
    pub fn build(self) -> Component {
        Component::Button(self.0)
    }
}
