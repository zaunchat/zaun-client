//! The start: records back, the user made on a first start, Features, Ready, subscriptions, the list.

use crate::types::{Config, Event, REACTION_EMOJI, features_with};

use super::agent_port::AgentPort;
use super::changes::Changes;
use super::load::load;
use super::machine::Engine;
use super::records::UserRecord;
use crate::store::StoreError;

impl<A: AgentPort> Engine<A> {
    /// Requests are taken only after this, so one made before `Ready` waits.
    pub fn start(&mut self, hello: &Config) -> Result<(), StoreError> {
        let (state, user) = load(&mut self.store)?;
        self.state = state;
        self.data_tags.clone_from(&hello.data_tags);
        self.deltas = hello.roster_deltas;
        self.keep_received = hello.keep_received_texts;
        self.received_cap = hello.received_texts_per_contact;
        self.trim_all_received();
        self.load_address()?;
        match user {
            Some(u) => self.state.user = u,
            None => self.save_user(UserRecord::named(&hello.name))?,
        }
        self.emit(Event::Features {
            features: features_with(&hello.relays),
            reactions: Some(REACTION_EMOJI.iter().map(|e| (*e).to_owned()).collect()),
        });
        self.emit(Event::Ready(self.profile_wire()));
        self.configure_files(hello)?;
        self.configure_relays(hello);
        self.agent
            .set_routing(hello.proxy_mode, hello.proxy_fallback);
        if let Err(e) = self.agent.subscribe_all(&mut self.store) {
            self.log
                .line(format_args!("subscribing failed: {}", e.detail()));
        }
        // The ratchets are loaded now: a friend kept before PQ was told lists it right away.
        let conns: Vec<_> = self.state.friends.values().map(|f| f.conn).collect();
        conns.iter().for_each(|c| self.note_pq(c));
        self.pump();
        self.watch_stored_syncs();
        // Out now, not lazily: what a waiting request answers must come after the list.
        self.state.chats_dirty = false;
        self.state.changed = Changes::default();
        let chats = self.chats();
        self.emit(chats);
        self.announce_address();
        self.start_check();
        Ok(())
    }
}
