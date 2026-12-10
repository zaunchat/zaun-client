//! Members by id and by name, for a client that loads only the members it shows
//! (`members.lazy`): `member.get_many` and `member.list`'s `query`.

use serde_json::json;
use zaun_community_protocol::command::member;
use zaun_community_protocol::ids::{CommunityId, MemberId};

use crate::client::Client;
use crate::error::Result;
use crate::lazy::{self, GetMany};

impl Client {
    /// Loads the members of `ids` the cache does not hold (`member.get_many`, 100 at a time);
    /// returns the ids it loaded. A host without `members.lazy` refuses with
    /// `UNSUPPORTED_COMMAND`.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn fetch_members_by_id(
        &self,
        community: CommunityId,
        ids: &[MemberId],
    ) -> Result<Vec<MemberId>> {
        let want = self.with_cache(|cache| {
            let held = cache.get(&community);
            lazy::chunks(ids, |m| held.is_some_and(|c| c.members.contains_key(m)))
        });
        let mut loaded = Vec::new();
        for mut chunk in want {
            // An id in neither list did not fit the host's page: it goes again.
            while !chunk.is_empty() {
                let many = self.command(
                    community,
                    None,
                    GetMany {
                        member_ids: chunk.clone(),
                    },
                )?;
                if many.members.is_empty() && many.missing.is_empty() {
                    break;
                }
                chunk.retain(|m| {
                    !many.missing.contains(m) && !many.members.iter().any(|x| x.member_id == *m)
                });
                self.with_cache(|cache| {
                    if let Some(c) = cache.get_mut(&community) {
                        for m in &many.members {
                            c.members.insert(m.member_id, m.clone());
                        }
                    }
                });
                loaded.extend(many.members.iter().map(|m| m.member_id));
            }
        }
        Ok(loaded)
    }

    /// The members whose display name starts with `query` (ignoring case), at most `limit`
    /// (1–200), from the host (`member.list` `query`), into the cache; their ids.
    ///
    /// # Errors
    /// The host refused or did not answer.
    pub(crate) fn search_members(
        &self,
        community: CommunityId,
        query: &str,
        limit: u32,
    ) -> Result<Vec<MemberId>> {
        let body = json!({ "query": query, "limit": limit.clamp(1, 200) });
        let page = self.command_json::<member::List>(community, None, body)?;
        let ids = page.members.iter().map(|m| m.member_id).collect();
        self.with_cache(|cache| {
            if let Some(c) = cache.get_mut(&community) {
                for m in page.members {
                    c.members.insert(m.member_id, m);
                }
            }
        });
        Ok(ids)
    }
}
