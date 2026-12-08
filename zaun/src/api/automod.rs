//! AutoMod rules (specification §8.17), per-command permissions (§8.14 "Command
//! permissions") and a bot's logs (§8.13 "Logs"): the community manager's and the owner's views.

use zaun_community_protocol::command::app::PermissionsGet;
use zaun_community_protocol::command::automod::{Create, Delete, List, Update};
use zaun_community_protocol::command::bot::{LogLevel, LogPage, Logs};
use zaun_community_protocol::command::object::{AutomodRule, CommandOverride, CommandPermissions};
use zaun_community_protocol::ids::{AutomodRuleId, BotId, CommandId};

use crate::error::Result;
use crate::objects::Community;

impl Community {
    /// The community's AutoMod rules, in creation order (`MANAGE_COMMUNITY`).
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn automod_rules(&self) -> Result<Vec<AutomodRule>> {
        Ok(self.client.command(self.id, None, List {})?.rules)
    }

    /// Creates an AutoMod rule (`MANAGE_COMMUNITY`, at most 10); returns it as the host keeps
    /// it.
    ///
    /// # Errors
    /// A rule the protocol refuses (checked before it is sent), or the host refused (a
    /// regex too large, an unknown role or channel, the 10 rules) or did not answer.
    pub fn create_automod_rule(&self, rule: Create) -> Result<AutomodRule> {
        self.client.command(self.id, None, rule)
    }

    /// Changes an AutoMod rule: the fields `patch` sets (its `rule_id` names the rule).
    ///
    /// # Errors
    /// As [`create_automod_rule`](Self::create_automod_rule); a trigger of another kind.
    pub fn update_automod_rule(&self, patch: Update) -> Result<AutomodRule> {
        self.client.command(self.id, None, patch)
    }

    /// Deletes an AutoMod rule.
    ///
    /// # Errors
    /// The host refused (`NOT_FOUND`) or did not answer.
    pub fn delete_automod_rule(&self, rule: AutomodRuleId) -> Result<()> {
        self.client
            .command(self.id, None, Delete { rule_id: rule })
            .map(drop)
    }

    /// The permission overrides of bot `bot`'s commands (`MANAGE_COMMUNITY`): the bot-wide
    /// list (`command_id: None`) first, then each command with overrides of its own.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub fn command_permissions(&self, bot: BotId) -> Result<Vec<CommandPermissions>> {
        let body = PermissionsGet { bot_id: bot };
        Ok(self.client.command(self.id, None, body)?.permissions)
    }

    /// Replaces the overrides of one of `bot`'s commands, or (`command: None`) its bot-wide
    /// list; `[]` removes them. Needs `MANAGE_COMMUNITY`, and `MANAGE_ROLES` when the old or
    /// new list names a role. Returns the list as the host keeps it.
    ///
    /// # Errors
    /// The host refused (an unknown target, another bot's command) or did not answer.
    pub fn set_command_permissions(
        &self,
        bot: BotId,
        command: Option<CommandId>,
        overrides: Vec<CommandOverride>,
    ) -> Result<CommandPermissions> {
        let body = CommandPermissions {
            bot_id: bot,
            command_id: command,
            overrides,
        };
        self.client.command(self.id, None, body)
    }

    /// The owner reads a bot's recent log entries, newest first: up to `limit` (1–200) older
    /// than cursor `before`, at `level` or more severe. Every read is audited.
    ///
    /// # Errors
    /// The host refused (not the owner) or did not answer.
    pub fn bot_logs(
        &self,
        bot: BotId,
        before: Option<String>,
        limit: Option<u32>,
        level: Option<LogLevel>,
    ) -> Result<LogPage> {
        let body = Logs {
            bot_id: bot,
            before,
            limit,
            level,
        };
        self.client.command(self.id, None, body)
    }
}
