//! Typing on a channel handle: say this member is typing, and read who else is.

use zaun_community_protocol::command::channel::Update;
use zaun_community_protocol::json::Patch;
use zaun_community_protocol::model::TypingMode;

use crate::driver::Request;
use crate::error::Result;
use crate::objects::Channel;
use crate::typing::TypingNow;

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
