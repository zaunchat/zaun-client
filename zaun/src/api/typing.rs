//! Typing on a channel handle: say this member is typing, and read who else is.

use zaun_community_protocol::command::channel::Update;
use zaun_community_protocol::ids::{ChannelId, CommunityId};
use zaun_community_protocol::json::Patch;
use zaun_community_protocol::model::TypingMode;

use crate::client::Client;
use crate::driver::Request;
use crate::error::Result;
use crate::objects::Channel;
use crate::typing::TypingNow;

impl Client {
    /// Tells `community`'s host which channel this client views (`None`: none, say while the
    /// window is hidden). The host pushes a channel's messages and other events in full only
    /// while it is viewed (and mentions of this member anywhere); every other channel's come
    /// as unread counts ([`Channel::unread`](crate::Channel::unread)) and are read from the
    /// cursor when it is viewed. It forwards typing only to members viewing the channel, never
    /// tells anyone else what they view, and forgets it with the connection; the latest call
    /// per community is sent again after each reconnection, `None` (no channel) included.
    ///
    /// # Errors
    /// [`Error::Closed`](crate::Error::Closed) once the client stopped.
    pub fn set_viewing(&self, community: CommunityId, channel: Option<ChannelId>) -> Result<()> {
        self.tell(Request::Viewing { community, channel })
    }
}

impl Channel {
    /// Tells the host this member is typing here; call it while the user types (the host
    /// forwards at most one signal per member per channel per 3 s). Returns `false` without
    /// sending anything in a channel whose typing is `off`.
    ///
    /// # Errors
    /// [`Error::Closed`](crate::Error::Closed) when the client stopped.
    pub fn start_typing(&self) -> Result<bool> {
        if self.typing_mode() == TypingMode::Off {
            return Ok(false);
        }
        self.community.client.tell(Request::Typing {
            community: self.community.id,
            channel: self.id,
        })?;
        Ok(true)
    }

    /// Tells the host this member stopped typing here: call it when the draft becomes empty or
    /// the composer loses focus (sending the message ends it on its own). Others stop seeing
    /// this member type at once instead of after the host's 6 s. Sends nothing unless
    /// [`start_typing`](Self::start_typing) went lately.
    ///
    /// # Errors
    /// [`Error::Closed`](crate::Error::Closed) when the client stopped.
    pub fn stop_typing(&self) -> Result<()> {
        self.community.client.tell(Request::StopTyping {
            community: self.community.id,
            channel: self.id,
        })
    }

    /// Says this client views this channel, so its typing reaches here
    /// ([`Client::set_viewing`]).
    ///
    /// # Errors
    /// [`Error::Closed`](crate::Error::Closed) when the client stopped.
    pub fn view(&self) -> Result<()> {
        self.community.client.tell(Request::Viewing {
            community: self.community.id,
            channel: Some(self.id),
        })
    }

    /// Who else is typing here now: members by id in a `named` channel, only how many in an
    /// `anonymous` one; `None` when nobody is (or the channel's typing is `off`).
    #[must_use]
    pub fn typing(&self) -> Option<TypingNow> {
        let now = self.community.client.now_ms();
        self.community
            .client
            .read(&self.community.id, |c| c.typing_in(&self.id, now).cloned())
            .flatten()
    }

    /// Sets who sees typing here (`channel.update`, needs `MANAGE_CHANNELS`): `Named`,
    /// `Anonymous` or `Off`. The cache follows with the host's `channel.updated`.
    ///
    /// # Errors
    /// [`Error::Refused`](crate::Error::Refused) (`FORBIDDEN` without the permission), or no
    /// answer.
    pub fn set_typing_mode(&self, mode: TypingMode) -> Result<()> {
        let body = Update {
            typing: Patch::Set(mode),
            ..Update::default()
        };
        self.community
            .client
            .command(self.community.id, Some(self.id), body)
            .map(drop)
    }

    /// The channel's typing setting (`named` when the cache does not have it).
    #[must_use]
    pub fn typing_mode(&self) -> TypingMode {
        self.community
            .client
            .read(&self.community.id, |c| c.typing_mode(&self.id))
            .unwrap_or_default()
    }
}
