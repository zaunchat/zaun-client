//! Application data heard: a content type the client registered becomes `Event::Data`, not a message.

use serde_json::{Map, Value};

use crate::chat::ChatEvent;
use crate::chat::app_data::data_of;
use crate::chat::container::MsgContainer;
use crate::chat::content::MsgContent;
use crate::engine::agent_port::AgentPort;
use crate::engine::machine::Engine;

impl<A: AgentPort> Engine<A> {
    /// The tag and data of `c` when its content type is registered. One with a file stays a
    /// message, so the file can still be received.
    pub(crate) fn data_in(&self, c: &MsgContainer) -> Option<(String, Map<String, Value>)> {
        if !self.is_data(c) {
            return None;
        }
        let (tag, json) = data_of(&c.content)?;
        Some((tag.to_owned(), json))
    }

    /// Whether `c` is application data: a registered content type and no file.
    fn is_data(&self, c: &MsgContainer) -> bool {
        c.file.is_none()
            && matches!(&c.content, MsgContent::Unknown { tag, .. } if self.data_tags.contains(tag))
    }

    /// Whether `e` is application data. Data keeps no chat item on either side, so no receipt
    /// is sent for it: there is no item a receipt could mark delivered, and each one would be
    /// a message more, both ways, on the connection the data shares.
    pub(crate) fn is_data_event(&self, e: &ChatEvent) -> bool {
        matches!(e, ChatEvent::MsgNew(c) if self.is_data(c))
    }
}
