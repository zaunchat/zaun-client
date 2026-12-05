//! What friends send in direct chats other than files: kept, kept up to a number per friend, or only told (`ClientBuilder::keep_received_texts`, `received_texts_per_contact`).

use crate::types::model::{ChatMessage, ChatRef, MessageAuthor, MessageBody};

use crate::engine::agent_port::AgentPort;
use crate::engine::error::Result;
use crate::engine::machine::Engine;
use crate::engine::records::{ItemRecord, decode, keys};
use crate::store::StoreError;

/// Items read per page while looking for a friend's received items.
const PAGE: u32 = 500;

/// A friend's item in their direct chat that is not a file. File offers stay whatever the
/// settings say: their downloads read them.
pub(crate) fn is_received(chat: ChatRef, item: &ItemRecord) -> bool {
    let ChatRef::Direct(_) = chat else {
        return false;
    };
    if item.author != MessageAuthor::Friend {
        return false;
    }
    match item.body {
        MessageBody::Voice(_)
        | MessageBody::Gif(_)
        | MessageBody::Image(_)
        | MessageBody::Video(_)
        | MessageBody::File(_) => false,
        MessageBody::Text(_)
        | MessageBody::Notice(_)
        | MessageBody::Call(_)
        | MessageBody::Stream(_)
        | MessageBody::Deleted => true,
    }
}

impl<A: AgentPort> Engine<A> {
    /// Whether the store keeps `item`: all but a friend's received items while those are off.
    pub(crate) fn keeps(&self, chat: ChatRef, item: &ItemRecord) -> bool {
        !is_received(chat, item) || (self.keep_received && self.received_cap != Some(0))
    }

    /// An item told but not stored: it takes an id no stored item will have, and nothing else
    /// (no shared id to find it by, no timer, no place in the chat list).
    pub(crate) fn told_only(
        &mut self,
        chat: ChatRef,
        item: &ItemRecord,
    ) -> Result<ChatMessage, StoreError> {
        let id = self.store.reserve_item_id(&keys::chat(chat))?;
        Ok(item.to_wire(id, chat, self.read_mark(chat)))
    }

    /// `item` was just stored: the friend's received items past the cap go. A failure is
    /// logged, not returned, as the item itself is in.
    pub(crate) fn after_stored(&mut self, chat: ChatRef, item: &ItemRecord) {
        let (ChatRef::Direct(friend), Some(max)) = (chat, self.received_cap) else {
            return;
        };
        if !is_received(chat, item) {
            return;
        }
        if let Err(e) = self.trim_received(friend, max) {
            self.log
                .line(format_args!("received messages not trimmed: {}", e.detail));
        }
    }

    /// At the start: what the settings no longer keep goes from every friend's chat.
    pub(crate) fn trim_all_received(&mut self) {
        let max = match (self.keep_received, self.received_cap) {
            (false, _) => 0,
            (true, Some(max)) => max,
            (true, None) => return,
        };
        let friends: Vec<i64> = self.state.friends.keys().copied().collect();
        for friend in friends {
            let chat = ChatRef::Direct(friend);
            let done = self.trim_received(friend, max).and_then(|gone| {
                if gone > 0 {
                    self.reload_last(chat)
                } else {
                    Ok(())
                }
            });
            if let Err(e) = done {
                self.log
                    .line(format_args!("received messages not trimmed: {}", e.detail));
            }
        }
    }

    /// Deletes the friend's received items past the newest `max`; how many went.
    fn trim_received(&mut self, friend: i64, max: u32) -> Result<usize> {
        let chat = ChatRef::Direct(friend);
        let (mut seen, mut old, mut before) = (0u32, Vec::new(), None);
        loop {
            let page = self.store.page(&keys::chat(chat), before, PAGE)?;
            let Some(&(oldest, _)) = page.first() else {
                break;
            };
            for (id, bytes) in page.into_iter().rev() {
                let it: ItemRecord = decode(&bytes)?;
                if is_received(chat, &it) {
                    seen = seen.saturating_add(1);
                    if seen > max {
                        old.push((id, it));
                    }
                }
            }
            before = Some(oldest);
        }
        let mark = self.read_mark(chat);
        let gone = old.len();
        for (id, it) in old {
            // A file message the friend deleted is a `Deleted` item that may still hold its file.
            self.drop_item_file(chat, id)?;
            self.remove_item(chat, id, &it)?;
            // As `unread_after` counts: their items past the mark, notices aside.
            if id > mark && !matches!(it.body, MessageBody::Notice(_)) {
                self.uncount(chat)?;
            }
        }
        Ok(gone)
    }

    /// The chat list shows the newest item left, not the deleted one `remove_item` put there.
    fn reload_last(&mut self, chat: ChatRef) -> Result<()> {
        self.state.last.remove(&chat);
        if let Some((id, bytes)) = self.store.page(&keys::chat(chat), None, 1)?.pop() {
            let item: ItemRecord = decode(&bytes)?;
            let m = item.to_wire(id, chat, self.read_mark(chat));
            self.state.last.insert(chat, m);
        }
        Ok(())
    }
}
