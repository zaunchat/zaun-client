//! A bot's answer to an interaction (§8.14 callback types 4–9).

use zaun_community_protocol::command::interaction::{ResponseData, ResponseType};
use zaun_community_protocol::command::object::{Choice, Component, MessageBody, flags};

/// What a bot answers an interaction with. Build one with the constructors.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub(crate) kind: ResponseType,
    pub(crate) data: ResponseData,
}

impl Response {
    /// A message in the channel (type 4).
    #[must_use]
    pub fn message(body: MessageBody) -> Self {
        Self {
            kind: ResponseType::ChannelMessage,
            data: ResponseData::Message(Box::new(body)),
        }
    }

    /// A text message in the channel.
    #[must_use]
    pub fn text(content: impl Into<String>) -> Self {
        Self::message(text(content))
    }

    /// A message only the invoker sees (type 4 with `EPHEMERAL`).
    #[must_use]
    pub fn ephemeral(mut body: MessageBody) -> Self {
        body.flags = Some(body.flags.unwrap_or(0) | flags::EPHEMERAL);
        Self::message(body)
    }

    /// "Thinking…" now, the message later with `edit_original` (type 5).
    #[must_use]
    pub fn defer(ephemeral: bool) -> Self {
        let flags = ephemeral.then_some(flags::EPHEMERAL);
        Self {
            kind: ResponseType::DeferredChannelMessage,
            data: ResponseData::Deferred { flags },
        }
    }

    /// Acknowledge a component click without a visible change yet (type 6).
    #[must_use]
    pub const fn defer_update() -> Self {
        Self {
            kind: ResponseType::DeferredUpdateMessage,
            data: ResponseData::None,
        }
    }

    /// Edit the message holding the clicked component (type 7).
    #[must_use]
    pub fn update(body: MessageBody) -> Self {
        Self {
            kind: ResponseType::UpdateMessage,
            data: ResponseData::Message(Box::new(body)),
        }
    }

    /// Autocomplete suggestions, up to 25 (type 8).
    #[must_use]
    pub fn choices(choices: Vec<Choice>) -> Self {
        Self {
            kind: ResponseType::AutocompleteResult,
            data: ResponseData::Autocomplete { choices },
        }
    }

    /// Open `modal` (type 9).
    #[must_use]
    pub fn show(modal: crate::ui::Modal) -> Self {
        Self::modal(modal.custom_id, modal.title, modal.components)
    }

    /// Open a modal (type 9): 1–5 labels or text displays.
    #[must_use]
    pub fn modal(
        custom_id: impl Into<String>,
        title: impl Into<String>,
        components: Vec<Component>,
    ) -> Self {
        Self {
            kind: ResponseType::Modal,
            data: ResponseData::Modal {
                custom_id: custom_id.into(),
                title: title.into(),
                components,
            },
        }
    }
}

/// A message body of just `content`.
#[must_use]
pub fn text(content: impl Into<String>) -> MessageBody {
    MessageBody {
        content: Some(content.into()),
        ..MessageBody::default()
    }
}
