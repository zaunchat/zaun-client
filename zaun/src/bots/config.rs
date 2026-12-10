//! A bot's settings (`bot.configure`, zaun:bot 0.2.0 `[config]`): the card declares them
//! (`BotCard::config`), the owner or a bot manager sets their values, and secret values are never
//! shown again.

use std::collections::BTreeMap;

use zaun_community_protocol::command::bot::{Configure, Configured};
use zaun_community_protocol::ids::BotId;

use crate::error::Result;
use crate::objects::Community;

/// The `bot.configure` body: `Some` sets a key's value, `None` clears it back to its default.
fn body<K, V>(bot: BotId, values: impl IntoIterator<Item = (K, Option<V>)>) -> Configure
where
    K: Into<String>,
    V: Into<String>,
{
    let mut out = Configure {
        bot_id: bot,
        set: BTreeMap::new(),
        unset: Vec::new(),
    };
    for (key, value) in values {
        let key = key.into();
        match value {
            Some(v) => {
                out.unset.retain(|k| *k != key);
                out.set.insert(key, v.into());
            }
            None => {
                out.set.remove(&key);
                if !out.unset.contains(&key) {
                    out.unset.push(key);
                }
            }
        }
    }
    out
}

impl Community {
    /// `MANAGE_BOTS` (the owner always): sets (`Some`) or clears (`None`, back to the default) the
    /// values of the settings `bot`'s manifest declares (its card's `config`), and answers every
    /// value the owner has set, a secret one as `"••••"`
    /// ([`MASKED`](crate::protocol::command::bot::MASKED)). The bot gets them at once. Keys are
    /// `[a-z][a-z0-9_]{0,63}`, values ≤ 4 KiB, ≤ 32 of each.
    ///
    /// # Errors
    /// A malformed key or value ([`Error::Protocol`](crate::Error::Protocol)), or the host refused:
    /// `FORBIDDEN` (no `MANAGE_BOTS`, or the bot is not below this member), `NOT_FOUND` (no such
    /// bot), `BAD_REQUEST` with field `config.<key>` (a key the manifest does not declare). Needs
    /// zaun-host 0.4.0.
    pub fn configure_bot<K, V>(
        &self,
        bot: BotId,
        values: impl IntoIterator<Item = (K, Option<V>)>,
    ) -> Result<BTreeMap<String, String>>
    where
        K: Into<String>,
        V: Into<String>,
    {
        let done: Configured = self.client.command(self.id, None, body(bot, values))?;
        Ok(done.values)
    }

    /// `MANAGE_BOTS` (the owner always): the values set for `bot`'s settings, a secret one as
    /// `"••••"`; a key not here uses its card's `default`.
    ///
    /// # Errors
    /// As [`configure_bot`](Self::configure_bot).
    pub fn bot_config(&self, bot: BotId) -> Result<BTreeMap<String, String>> {
        self.configure_bot(bot, std::iter::empty::<(String, Option<String>)>())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zaun_community_protocol::command::Validate;

    use super::*;

    const BOT: BotId = BotId::from_bytes([4; 16]);

    #[test]
    fn a_value_sets_a_key_none_clears_it_and_the_last_word_wins() {
        let b = body(
            BOT,
            [
                ("token", Some("s3cret")),
                ("greeting", None),
                ("media", Some("a")),
                ("media", None),
                ("greeting", Some("hi")),
            ],
        );
        b.validate().unwrap();
        assert_eq!(
            serde_json::to_value(&b).unwrap(),
            json!({ "bot_id": BOT, "set": { "greeting": "hi", "token": "s3cret" },
                    "unset": ["media"] })
        );
    }

    #[test]
    fn reading_the_settings_sends_neither_set_nor_unset() {
        let read = body(BOT, std::iter::empty::<(String, Option<String>)>());
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            json!({ "bot_id": BOT })
        );
        let bad = body(BOT, [("Not-a-key", Some("x"))]);
        assert!(bad.validate().is_err());
    }
}
