//! Members for JS without copying every member: the community without its members, chosen
//! members, the presences, and members loaded by id or by name (`members.lazy`).

use std::rc::Rc;

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use zaun_community_protocol::command::{self, Body};
use zaun_community_protocol::ids::{CommunityId, MemberId};

use super::client::{ZaunClient, id, named, rejected};
use super::convert::{failure, from_js, plain, to_js};
use super::shared::Shared;
use crate::driver::Request;
use crate::lazy::{self, GetMany};

#[wasm_bindgen(js_class = RawClient)]
impl ZaunClient {
    /// A copy of a community's cache like `community(id)`, without `members` and
    /// `presences`: what changes on most events, read without copying every member. `null`
    /// for a community this client is not in.
    #[wasm_bindgen(js_name = communityInfo)]
    pub fn community_info(&self, community: &str) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let mut cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(d) = cache.get_mut(&c) else {
            return Ok(JsValue::NULL);
        };
        // Moved out and back: the copy skips them without cloning them.
        let members = std::mem::take(&mut d.members);
        let presences = std::mem::take(&mut d.presences);
        let out = plain(d);
        d.members = members;
        d.presences = presences;
        Ok(out)
    }

    /// The members of `ids` the cache holds, by id (`{}` for a community this client is not
    /// in); ids it does not hold are left out.
    #[wasm_bindgen(unchecked_return_type = "Record<string, any>")]
    pub fn members(
        &self,
        community: &str,
        #[wasm_bindgen(unchecked_param_type = "string[]")] ids: JsValue,
    ) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let ids = member_ids(&ids)?;
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = serde_json::Map::new();
        if let Some(d) = cache.get(&c) {
            for m in ids {
                if let Some(member) = d.members.get(&m) {
                    out.insert(
                        m.to_b64(),
                        serde_json::to_value(member).unwrap_or(Value::Null),
                    );
                }
            }
        }
        Ok(to_js(&Value::Object(out)))
    }

    /// Every member not offline, as `presence.list` and `signal.presence` said:
    /// `[{ member_id, status, activity? }]`.
    #[wasm_bindgen(unchecked_return_type = "any[]")]
    pub fn presences(&self, community: &str) -> Result<JsValue, JsValue> {
        let c: CommunityId = id(community, "community")?;
        let cache = self
            .shared
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let list: Vec<_> = cache
            .get(&c)
            .map(|d| d.presences.values().collect())
            .unwrap_or_default();
        Ok(plain(&list))
    }

    /// Loads the members of `ids` the cache does not hold (`member.get_many`, 100 at a
    /// time); resolves with the ids it loaded. A host without `members.lazy` (zaun-host before
    /// 0.11.0) rejects with `UNSUPPORTED_COMMAND`.
    #[wasm_bindgen(js_name = fetchMembersById, unchecked_return_type = "Promise<string[]>")]
    pub fn fetch_members_by_id(
        &self,
        community: &str,
        #[wasm_bindgen(unchecked_param_type = "string[]")] ids: JsValue,
    ) -> js_sys::Promise {
        let target =
            id::<CommunityId>(community, "community").and_then(|c| Ok((c, member_ids(&ids)?)));
        let (c, ids) = match target {
            Ok(t) => t,
            Err(e) => return rejected(&e),
        };
        let chunks = {
            let cache = self
                .shared
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let held = cache.get(&c);
            lazy::chunks(&ids, |m| held.is_some_and(|d| d.members.contains_key(m)))
        };
        let shared = Rc::clone(&self.shared);
        wasm_bindgen_futures::future_to_promise(async move {
            let mut loaded = Vec::new();
            for chunk in chunks {
                loaded.extend(get_many(&shared, c, chunk).await?);
            }
            Ok(plain(
                &loaded.iter().map(MemberId::to_b64).collect::<Vec<_>>(),
            ))
        })
    }

    /// The members whose display name starts with `query` (ignoring case), at most `limit`
    /// (1–200), as the host finds them (`member.list` `query`), loaded into the cache;
    /// resolves with their ids.
    #[wasm_bindgen(js_name = searchMembers, unchecked_return_type = "Promise<string[]>")]
    pub fn search_members(&self, community: &str, query: &str, limit: u32) -> js_sys::Promise {
        let c: CommunityId = match id(community, "community") {
            Ok(c) => c,
            Err(e) => return rejected(&e),
        };
        let shared = Rc::clone(&self.shared);
        let body = json!({ "query": query, "limit": limit.clamp(1, 200) });
        wasm_bindgen_futures::future_to_promise(async move {
            let page = JsFuture::from(named(
                &shared,
                c,
                None,
                <command::member::List as Body>::NAME,
                body,
            ))
            .await?;
            let ids = keep(&shared, c, &from_js(&page)["members"]);
            Ok(plain(&ids.iter().map(MemberId::to_b64).collect::<Vec<_>>()))
        })
    }
}

/// One `member.get_many` for `chunk`, asked again for the ids that did not fit; the ids
/// loaded.
async fn get_many(
    shared: &Rc<Shared>,
    c: CommunityId,
    mut chunk: Vec<MemberId>,
) -> Result<Vec<MemberId>, JsValue> {
    let mut loaded = Vec::new();
    while !chunk.is_empty() {
        let body = GetMany {
            member_ids: chunk.clone(),
        };
        let answer = JsFuture::from(typed(shared, c, body)).await?;
        let answer = from_js(&answer);
        let got = keep(shared, c, &answer["members"]);
        let missing: Vec<MemberId> =
            serde_json::from_value(answer["missing"].clone()).unwrap_or_default();
        if got.is_empty() && missing.is_empty() {
            break;
        }
        chunk.retain(|m| !got.contains(m) && !missing.contains(m));
        loaded.extend(got);
    }
    Ok(loaded)
}

/// Puts the member objects of `list` into the cache; their ids.
fn keep(shared: &Rc<Shared>, c: CommunityId, list: &Value) -> Vec<MemberId> {
    let members = list.as_array().cloned().unwrap_or_default();
    let mut ids = Vec::new();
    if let Ok(mut cache) = shared.cache.lock()
        && let Some(d) = cache.get_mut(&c)
    {
        for m in members {
            if let Ok(m) = serde_json::from_value::<command::object::Member>(m) {
                ids.push(m.member_id);
                d.members.insert(m.member_id, m);
            }
        }
    }
    ids
}

/// Sends `body`, one of this crate's own command bodies, and resolves with its answer.
fn typed<B>(shared: &Rc<Shared>, community: CommunityId, body: B) -> js_sys::Promise
where
    B: Body + Send + 'static,
{
    let kind = B::NAME;
    shared.ask(
        |reply| Request::Command {
            community,
            kind,
            channel: None,
            send: Box::new(move |s, now| s.send(&body, Some(community), None, now)),
            reply,
        },
        move |r| Ok(to_js(&crate::named::answer(kind, r)?)),
        shared.timeout_ms,
        kind,
    )
}

fn member_ids(ids: &JsValue) -> Result<Vec<MemberId>, JsValue> {
    serde_json::from_value(from_js(ids))
        .map_err(|_| failure("bad_argument", "ids are not valid member ids"))
}
