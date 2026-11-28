//! After a restart: every saved community gets a session on its existing host connection.

use zaun_community_protocol::client::ExpectedHost;
use zaun_community_protocol::command::object::Binding;

use super::connect::session;
use super::run::Driver;
use super::state::{Link, Purpose};
use crate::cache::Community;
use crate::event::Event;

impl Driver {
    pub(crate) fn restore(&mut self) {
        for saved in self.store.load_all() {
            let Some(friend) = self.sx.friend(saved.friend) else {
                self.emit(Event::Disconnected(saved.community_id));
                continue;
            };
            let binding = Binding {
                community_id: saved.community_id,
                member_id: saved.member_id,
            };
            let mut s = session(ExpectedHost::Id(saved.host_id), |c| {
                c.community_id = Some(saved.community_id);
                c.binding = Some(binding);
            });
            s.cursors_mut().set_member(saved.member_seq);
            for (channel, seq) in &saved.channel_seqs {
                s.cursors_mut().set_channel(*channel, *seq);
            }
            let owner = self.store.load_key(&saved.community_id, "root.key").is_ok();
            if let Ok(mut cache) = self.cache.lock() {
                let c = Community::new(saved.community_id, saved.member_id, owner);
                cache.insert(saved.community_id, c);
            }
            let mut link = Link::new(saved.friend, s, Some(Purpose::Resume));
            link.community = Some(saved.community_id);
            if friend.ready() {
                self.hello(&mut link);
            }
            self.links.insert(saved.friend, link);
        }
    }
}
