//! The custom emoji and sticker catalogue across restarts (specification §8.16): kept as
//! `expressions.json` beside a community's state (public data, as the host sends it to every
//! member), loaded before the first hello, so the hello's snapshot can name its revision and
//! an unchanged catalogue costs an empty page. Bounded by the host's counts; it goes with the
//! community's other files when the community does.

use serde::{Deserialize, Serialize};
use zaun_community_protocol::command::object::Expression;
use zaun_community_protocol::ids::CommunityId;

use super::run::Driver;
use crate::cache::CommunityData;

/// The file name.
const FILE: &str = "expressions.json";

#[derive(Serialize, Deserialize)]
struct Saved {
    rev: String,
    items: Vec<Expression>,
}

impl Driver {
    /// The catalogue revision this client holds for `community`, if any.
    pub(crate) fn held_expressions_rev(&self, community: Option<CommunityId>) -> Option<String> {
        let cache = self.cache.lock().ok()?;
        cache.get(&community?)?.expressions_rev.clone()
    }

    /// Writes `community`'s catalogue; a failure is only a warning (the next session loads
    /// the whole catalogue again).
    pub(crate) fn save_expressions(&self, community: CommunityId) {
        let saved = self.cache.lock().ok().and_then(|cache| {
            let c = cache.get(&community)?;
            Some(Saved {
                rev: c.expressions_rev.clone()?,
                items: c.expressions.values().cloned().collect(),
            })
        });
        let Some(saved) = saved else {
            return;
        };
        let written = serde_json::to_vec(&saved)
            .map_err(|e| crate::error::Error::Store(e.to_string()))
            .and_then(|text| self.store.put_private(&community, FILE, &text));
        if let Err(e) = written {
            self.emit(crate::event::Event::Warning(format!("expressions: {e}")));
        }
    }

    /// Fills `c` with the catalogue saved for it, if one reads.
    pub(crate) fn load_expressions(&self, c: &mut CommunityData) {
        let Some(bytes) = self.store.get_private(&c.id, FILE) else {
            return;
        };
        if let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) {
            c.expressions = saved
                .items
                .into_iter()
                .map(|e| (e.expression_id, e))
                .collect();
            c.expressions_rev = Some(saved.rev);
        }
    }
}
