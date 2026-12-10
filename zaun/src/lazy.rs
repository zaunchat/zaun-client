//! Loading the members a client shows instead of every member (zaun-host 0.11.0's
//! `members.lazy`): paged `presence.list` with member objects, and `member.get_many`.
//!
//! The bodies are this crate's own until the pinned protocol crate has them; on the wire they
//! are the protocol's. A host without the capability ignores the new `presence.list` fields
//! (it answers the whole list, as before) and refuses `member.get_many` with
//! `UNSUPPORTED_COMMAND`.

use serde::{Deserialize, Serialize};
use zaun_community_protocol::command::object::Member;
use zaun_community_protocol::command::{Body, BodyError, Validate};
use zaun_community_protocol::event::PresenceSignal;
use zaun_community_protocol::ids::MemberId;

/// The capability: offered in every hello, and in the welcome when the host has it.
pub const CAPABILITY: &str = "members.lazy";
/// Presences (and members) per `presence.list` page.
pub const PRESENCE_PAGE: u32 = 200;
/// Ids per `member.get_many`.
pub const GET_MANY_MAX: usize = 100;

/// `presence.list`, paged, optionally with the listed members' objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PresencePage {
    /// Page start (exclusive): the last member of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<MemberId>,
    /// 1–200 presences per page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Also send the listed members' member objects.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub members: bool,
}

impl PresencePage {
    /// The page after `after`: with members when the host has the capability.
    #[must_use]
    pub const fn of(after: Option<MemberId>, lazy: bool) -> Self {
        Self {
            after,
            limit: if lazy { Some(PRESENCE_PAGE) } else { None },
            members: lazy,
        }
    }
}

impl Validate for PresencePage {
    fn validate(&self) -> Result<(), BodyError> {
        match self.limit {
            Some(l) if l == 0 || l > PRESENCE_PAGE => {
                Err(BodyError::bad("limit", "1 to 200 presences"))
            }
            _ => Ok(()),
        }
    }
}

impl Body for PresencePage {
    const NAME: &'static str = "presence.list";
    type Response = Presences;
}

/// A `presence.list` page.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Presences {
    /// The presences, by member id.
    pub presences: Vec<PresenceSignal>,
    /// The `after` of the next page; absent on the last (and from older hosts).
    #[serde(default)]
    pub next: Option<MemberId>,
    /// Members not offline, on every page together.
    #[serde(default)]
    pub count: Option<u32>,
    /// Admitted members.
    #[serde(default)]
    pub member_count: Option<u32>,
    /// The listed members' objects, when asked for.
    #[serde(default)]
    pub members: Vec<Member>,
}

/// `member.get_many`: 1–100 distinct members by id.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GetMany {
    /// The ids.
    pub member_ids: Vec<MemberId>,
}

impl Validate for GetMany {
    fn validate(&self) -> Result<(), BodyError> {
        let n = self.member_ids.len();
        if n == 0 || n > GET_MANY_MAX {
            return Err(BodyError::bad("member_ids", "1 to 100 members"));
        }
        let mut sorted = self.member_ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.len() == n {
            Ok(())
        } else {
            Err(BodyError::bad("member_ids", "each member once"))
        }
    }
}

impl Body for GetMany {
    const NAME: &'static str = "member.get_many";
    type Response = Many;
}

/// `member.get_many`'s answer. An id in neither list did not fit the host's page: ask again.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Many {
    /// The members the host shows, in the request's order.
    pub members: Vec<Member>,
    /// The ids it does not show (left, banned, unknown).
    #[serde(default)]
    pub missing: Vec<MemberId>,
}

/// `ids` without repeats and without the members `known` already holds, in chunks of
/// [`GET_MANY_MAX`].
pub fn chunks(ids: &[MemberId], known: impl Fn(&MemberId) -> bool) -> Vec<Vec<MemberId>> {
    let mut want: Vec<MemberId> = ids.iter().copied().filter(|m| !known(m)).collect();
    want.sort_unstable();
    want.dedup();
    want.chunks(GET_MANY_MAX)
        .map(<[MemberId]>::to_vec)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn id(n: u8) -> MemberId {
        MemberId::from_bytes([n; 16])
    }

    #[test]
    fn an_older_host_is_asked_for_the_whole_list_as_before() {
        let body = serde_json::to_value(PresencePage::of(None, false)).unwrap();
        assert_eq!(body, json!({}));
        let lazy = serde_json::to_value(PresencePage::of(Some(id(1)), true)).unwrap();
        assert_eq!(lazy["limit"], 200);
        assert_eq!(lazy["members"], true);
        assert!(lazy["after"].is_string());
    }

    #[test]
    fn an_older_hosts_answer_reads_as_one_last_page() {
        let page: Presences = serde_json::from_value(json!({ "presences": [] })).unwrap();
        assert_eq!(page.next, None);
        assert!(page.members.is_empty());
        assert_eq!(page.member_count, None);
    }

    #[test]
    fn get_many_takes_one_to_a_hundred_distinct_members() {
        assert!(GetMany { member_ids: vec![] }.validate().is_err());
        assert!(
            GetMany {
                member_ids: vec![id(1), id(1)]
            }
            .validate()
            .is_err()
        );
        assert!(
            GetMany {
                member_ids: (0..=100).map(id).collect()
            }
            .validate()
            .is_err()
        );
        assert!(
            GetMany {
                member_ids: vec![id(1), id(2)]
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn chunks_skip_known_and_repeated_members() {
        let ids: Vec<MemberId> = (0..=250).map(|n| id((n % 250) as u8)).collect();
        let got = chunks(&ids, |m| *m == id(0));
        assert_eq!(got.iter().map(Vec::len).collect::<Vec<_>>(), [100, 100, 49]);
    }
}
