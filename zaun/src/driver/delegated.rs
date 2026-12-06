//! A welcome whose delegation does not list the address this client dialled (specification
//! §4.2 field 5): whoever answered may be relaying or impersonating the community's host. The
//! session sent nothing secret; the driver gives up on that connection and tells the
//! application, and never tries it again by itself.

use super::connect::{fail, fail_waiters};
use super::run::Driver;
use super::state::Purpose;
use crate::error::Error;
use crate::event::Event;

impl Driver {
    /// `WelcomeError::HostAddressNotDelegated` on connection `friend`.
    pub(crate) fn not_delegated(&mut self, friend: i64) {
        if let Some(community) = self.move_on(friend) {
            // Another address of the move would be dialled next; this one is refused for good.
            self.drop_move_link(Some(friend));
            self.emit(Event::HostNotDelegated(community));
            return self.move_done(community, Err(Error::HostAddressNotDelegated));
        }
        let Some(link) = self.links.remove(&friend) else {
            return;
        };
        fail_waiters(link.waiters, || Error::HostAddressNotDelegated);
        match link.purpose {
            Some(p @ (Purpose::Join { .. } | Purpose::Create { .. })) => {
                let _ = self.sx.remove_friend(friend);
                fail(p, Error::HostAddressNotDelegated);
            }
            // A saved community: its connection and state stay, and nothing more is sent on
            // it until a restart.
            Some(Purpose::Resume) | None => {
                if let Some(community) = link.community {
                    crate::voice::end(&self.voice, community);
                    self.emit(Event::HostNotDelegated(community));
                    self.emit(Event::Disconnected(community));
                }
            }
            Some(Purpose::Move(community)) => {
                self.emit(Event::HostNotDelegated(community));
                self.move_done(community, Err(Error::HostAddressNotDelegated));
            }
        }
    }
}
