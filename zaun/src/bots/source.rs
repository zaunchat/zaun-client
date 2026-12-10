//! Installs and updates from a registry: the package with the signed catalog it was listed in,
//! so the host can confirm where the bot came from (`source` on the bot card).

use zaun_community_protocol::command::bot::{self, GrantChoice, Install, InstallSource};
use zaun_community_protocol::command::object::BotCard;
use zaun_community_protocol::ids::{AttachmentId, BotId};

use crate::error::Result;
use crate::objects::Community;

impl Community {
    /// `MANAGE_BOTS` (the owner always): [`install_bot`](Self::install_bot) with the registry
    /// `source` the package was verified against: the uploaded `catalog.json`, its signature and,
    /// for a version not in the catalog's `latest`, the uploaded history file. The host checks the
    /// source offline against its own registry keys; one that does not verify installs as `direct`.
    ///
    /// # Errors
    /// As [`install_bot`](Self::install_bot), and `BAD_REQUEST` for a source that repeats an
    /// attachment or has a blank signature.
    pub fn install_bot_from(
        &self,
        package: AttachmentId,
        grants: Option<GrantChoice>,
        role_position: Option<u32>,
        source: InstallSource,
    ) -> Result<BotCard> {
        let body = Install {
            package,
            grants,
            role_position,
            source: Some(source),
        };
        self.client.command(self.id, None, body)
    }

    /// `MANAGE_BOTS` (the owner always): [`update_bot`](Self::update_bot) with the registry
    /// `source` the new package was verified against, as for
    /// [`install_bot_from`](Self::install_bot_from).
    ///
    /// # Errors
    /// As [`install_bot_from`](Self::install_bot_from).
    pub fn update_bot_from(
        &self,
        bot: BotId,
        package: AttachmentId,
        source: InstallSource,
    ) -> Result<BotCard> {
        let body = bot::Update {
            bot_id: bot,
            package,
            source: Some(source),
        };
        self.client.command(self.id, None, body)
    }
}
