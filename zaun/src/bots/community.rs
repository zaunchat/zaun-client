//! Bots and commands on a community: the cached lists, the owner's management, and a bot's
//! own command list.

use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::command::app;
use zaun_community_protocol::command::bot::{
    self, Bots, Disable, Enable, GrantChoice, Install, Register, Remove, Target,
};
use zaun_community_protocol::command::object::{ApplicationCommand, BotCard, Capabilities};
use zaun_community_protocol::ids::{AttachmentId, BotId};

use crate::error::Result;
use crate::objects::{Community, Member, Role};

impl Community {
    /// Every bot command in the community, as last heard (each with its `bot_id`).
    #[must_use]
    pub fn commands(&self) -> Vec<ApplicationCommand> {
        self.read(|c| c.commands.values().cloned().collect())
            .unwrap_or_default()
    }

    /// The installed bots' public cards, as last heard.
    #[must_use]
    pub fn bots(&self) -> Vec<BotCard> {
        self.read(|c| c.bots.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Asks the host for every bot's card (the owner and bot managers also get each bot's
    /// full request).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn fetch_bots(&self) -> Result<Vec<BotCard>> {
        let page: Bots = self.client.command(self.id, None, bot::List {})?;
        Ok(page.bots)
    }

    /// Asks the host for one bot's card.
    ///
    /// # Errors
    /// The host refused (`NOT_FOUND`) or did not answer.
    pub fn bot(&self, bot: BotId) -> Result<BotCard> {
        self.client.command(self.id, None, Target { bot_id: bot })
    }

    /// `MANAGE_BOTS` (the owner always): installs the `.zbot` package uploaded as `package` (an
    /// attachment not on a message). `grants` absent: everything the manifest asks for, within the
    /// host's ceiling.
    ///
    /// The package must be kept on the host: upload it with
    /// [`UploadOptions::keep`](crate::UploadOptions::keep) (`Channel::upload`); a relay-only
    /// one is refused (`CONFLICT{invalid_state}`). The same holds for a registry source's
    /// catalog and history ([`install_bot_from`](Self::install_bot_from)).
    ///
    /// # Errors
    /// The host refused (no `MANAGE_BOTS`, a role position or grant this member may not give,
    /// a bad package, over the ceiling) or did not answer.
    pub fn install_bot(
        &self,
        package: AttachmentId,
        grants: Option<GrantChoice>,
        role_position: Option<u32>,
    ) -> Result<BotCard> {
        let body = Install {
            package,
            grants,
            role_position,
            source: None,
        };
        self.client.command(self.id, None, body)
    }

    /// `MANAGE_BOTS` (the owner always): updates a bot to a newer package of the same publisher.
    ///
    /// # Errors
    /// As [`install_bot`](Self::install_bot).
    pub fn update_bot(&self, bot: BotId, package: AttachmentId) -> Result<BotCard> {
        self.client.command(
            self.id,
            None,
            bot::Update {
                bot_id: bot,
                package,
                source: None,
            },
        )
    }

    /// `MANAGE_BOTS` (the owner always): replaces a bot's grants (approves a waiting update when it
    /// covers it).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn grant_bot(
        &self,
        bot: BotId,
        permissions: Option<Permissions>,
        capabilities: Option<Capabilities>,
    ) -> Result<BotCard> {
        let body = bot::Grant {
            bot_id: bot,
            permissions,
            capabilities,
        };
        self.client.command(self.id, None, body)
    }

    /// `MANAGE_BOTS` (the owner always): starts a disabled bot.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn enable_bot(&self, bot: BotId) -> Result<BotCard> {
        self.client.command(self.id, None, Enable { bot_id: bot })
    }

    /// `MANAGE_BOTS` (the owner always): stops a bot and hides its commands.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn disable_bot(&self, bot: BotId) -> Result<BotCard> {
        self.client.command(self.id, None, Disable { bot_id: bot })
    }

    /// `MANAGE_BOTS` (the owner always): removes a bot, its role and commands (and its data unless
    /// `keep_data`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn remove_bot(&self, bot: BotId, keep_data: bool) -> Result<()> {
        let body = Remove {
            bot_id: bot,
            delete_data: Some(!keep_data),
        };
        self.client.command(self.id, None, body).map(|_| ())
    }

    /// `MANAGE_BOTS` (the owner always): marks `member` (a client connected over SimpleX) as an
    /// external bot.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn register_bot(&self, member: &Member, name: Option<&str>) -> Result<BotCard> {
        let body = Register {
            member_id: member.id,
            name: name.map(str::to_owned),
        };
        self.client.command(self.id, None, body)
    }

    /// As a bot: replaces this bot's whole command list; answers it with the host's ids.
    ///
    /// # Errors
    /// The host refused (this member is not a bot, a command breaks the rules).
    pub fn set_commands(
        &self,
        commands: Vec<ApplicationCommand>,
    ) -> Result<Vec<ApplicationCommand>> {
        let set: app::Commands = self.client.command(self.id, None, app::Set { commands })?;
        Ok(set.commands)
    }
}

impl Member {
    /// The bot this member is, if it is one.
    #[must_use]
    pub fn bot_id(&self) -> Option<BotId> {
        self.community
            .read(|c| c.members.get(&self.id).and_then(|m| m.bot_id))
            .flatten()
    }

    /// Whether this member is a bot.
    #[must_use]
    pub fn is_bot(&self) -> bool {
        self.bot_id().is_some()
    }
}

impl Role {
    /// The bot whose managed role this is: only that bot holds it, and only `bot.grant`'s
    /// grants change it.
    #[must_use]
    pub fn managed_by(&self) -> Option<BotId> {
        self.community
            .read(|c| c.roles.get(&self.id).and_then(|r| r.managed_by))
            .flatten()
    }
}

impl Member {
    /// Whether this member may use `command` in `channel` (a local view; the host decides).
    #[must_use]
    pub fn can_use(&self, command: &ApplicationCommand, channel: &crate::Channel) -> bool {
        let now = self.community.client.now_ms();
        self.community
            .read(|c| c.can_use(&self.id, &channel.id, command, now))
            .unwrap_or(false)
    }
}
