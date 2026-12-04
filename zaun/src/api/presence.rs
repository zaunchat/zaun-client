//! Presence and custom status on the client and its handles (specification §8.3, §10.5).

use zaun_community_protocol::command::object::{Activity, Member as MemberData};
use zaun_community_protocol::command::presence::StatusSet;
use zaun_community_protocol::command::signal::PresenceStatus;

use crate::client::Client;
use crate::driver::Request;
use crate::error::Result;
use crate::objects::{Community, Member};
use crate::presence::Presence;

impl Client {
    /// Sets this member's status and activity in every community: `Online`, `Idle`, `Dnd` or
    /// `Invisible` (everyone else sees `Offline`). The host shows at most one change per 3 s;
    /// the latest call wins and is sent again after each reconnection.
    ///
    /// # Errors
    /// [`Error::Closed`](crate::Error::Closed) once the client stopped.
    pub fn set_presence(&self, status: PresenceStatus, activity: Option<Activity>) -> Result<()> {
        self.tell(Request::Presence { status, activity })
    }
}

impl Community {
    /// The presence of every member who is not offline.
    #[must_use]
    pub fn presences(&self) -> Vec<Presence> {
        self.read(|c| c.presences.values().map(Presence::from).collect())
            .unwrap_or_default()
    }

    /// Sets this member's custom status here (text, emoji, and when the host clears it, ms);
    /// `None` for both text and emoji clears it. Everyone else gets a member update.
    ///
    /// # Errors
    /// The host's refusal (`PAYLOAD_TOO_LARGE` past 128 characters, `BAD_REQUEST`), or a
    /// connection error.
    pub fn set_status_text(
        &self,
        text: Option<&str>,
        emoji: Option<&str>,
        expires_at: Option<u64>,
    ) -> Result<MemberData> {
        let body = StatusSet {
            text: text.map(str::to_owned),
            emoji: emoji.map(str::to_owned),
            expires_at,
        };
        self.client.command(self.id, None, body)
    }
}

impl Member {
    /// What this member is doing and whether they are online (offline when unknown).
    #[must_use]
    pub fn presence(&self) -> Presence {
        self.community
            .read(|c| c.presence_of(self.id))
            .unwrap_or(Presence {
                member: self.id,
                status: PresenceStatus::Offline,
                activity: None,
            })
    }

    /// Their custom status text, if they set one.
    #[must_use]
    pub fn status_text(&self) -> Option<String> {
        self.community
            .read(|c| c.members.get(&self.id).and_then(|m| m.status_text.clone()))
            .flatten()
    }

    /// Their custom status emoji, if they set one.
    #[must_use]
    pub fn status_emoji(&self) -> Option<String> {
        self.community
            .read(|c| c.members.get(&self.id).and_then(|m| m.status_emoji.clone()))
            .flatten()
    }
}
