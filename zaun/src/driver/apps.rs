//! Bots and their commands (§8.13, §8.14): asked for once a community's snapshot loaded;
//! `bot.*` and `command.updated` events keep them current after that.

use std::collections::BTreeMap;

use zaun_community_protocol::client::Response;
use zaun_community_protocol::command::{app, bot};
use zaun_community_protocol::ids::BotId;

use super::run::Driver;
use super::state::Waiter;
use crate::event::Event;

/// Which list a response fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppsPart {
    /// `command.list`.
    Commands,
    /// `bot.list`.
    Bots,
}

impl Driver {
    /// Asks for the community's bots and commands. A host without bots refuses both; the
    /// lists then stay empty.
    pub(crate) fn request_apps(&mut self, friend: i64) {
        let now = self.now();
        let Some(link) = self.links.get_mut(&friend) else {
            return;
        };
        let Some(community) = link.community else {
            return;
        };
        if let Ok(id) = link.session.send(&app::List {}, Some(community), None, now) {
            link.waiters.insert(id, Waiter::Apps(AppsPart::Commands));
        }
        if let Ok(id) = link.session.send(&bot::List {}, Some(community), None, now) {
            link.waiters.insert(id, Waiter::Apps(AppsPart::Bots));
        }
    }

    pub(crate) fn apps_page(&mut self, friend: i64, part: AppsPart, r: &Response) {
        let Some(community) = self.links.get(&friend).and_then(|l| l.community) else {
            return;
        };
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        let Some(c) = cache.get_mut(&community) else {
            return;
        };
        match part {
            AppsPart::Commands => {
                let Ok(list) = r.decode::<app::List>() else {
                    return;
                };
                let mut by_bot: BTreeMap<BotId, Vec<_>> = BTreeMap::new();
                for cmd in list.commands {
                    if let Some(b) = cmd.bot_id {
                        by_bot.entry(b).or_default().push(cmd);
                    }
                }
                c.commands.clear();
                for (b, cmds) in by_bot {
                    c.set_commands(b, &cmds);
                }
            }
            AppsPart::Bots => {
                let Ok(list) = r.decode::<bot::List>() else {
                    return;
                };
                c.bots = list.bots.into_iter().map(|b| (b.bot_id, b)).collect();
                drop(cache);
                self.emit(Event::Apps(community));
            }
        }
    }
}
