//! Presence out: the wish is said again after every welcome (a hello clears the status), and
//! never inside the host's window, which outlives the hello.

use zaun_community_protocol::command::signal::PresenceStatus;

use super::presence::PresenceOut;

const FRIEND: i64 = 7;

#[test]
fn a_welcome_makes_the_wish_due_again_after_the_hosts_window() {
    let mut p = PresenceOut {
        wish: Some((PresenceStatus::Idle, None)),
        ..PresenceOut::default()
    };
    p.sent_ms.insert(FRIEND, 1_000);
    assert!(!p.may_send(FRIEND, 10_000), "told already");

    // A reconnection 1 s later: due, but the host still holds the window.
    p.welcomed(FRIEND);
    assert!(!p.may_send(FRIEND, 2_000));
    assert!(p.may_send(FRIEND, 4_000));
}

#[test]
fn without_a_wish_a_welcome_says_nothing() {
    let mut p = PresenceOut::default();
    p.welcomed(FRIEND);
    assert!(!p.may_send(FRIEND, 0));
}

#[cfg(not(target_arch = "wasm32"))]
mod driver {
    use serde_json::value::RawValue;
    use zaun_community_protocol::client::ReceivedEvent;
    use zaun_community_protocol::command::signal::PresenceStatus;
    use zaun_community_protocol::envelope::{EventEnvelope, Stream};
    use zaun_community_protocol::event::{Event as Catalogue, PresenceSignal, PresenceSignals};
    use zaun_community_protocol::ids::MemberId;

    use crate::driver::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
    use crate::event::Event;

    fn presence(n: u8, status: PresenceStatus) -> PresenceSignal {
        PresenceSignal {
            member_id: MemberId::from_bytes([n; 16]),
            status,
            activity: None,
        }
    }

    #[test]
    fn a_signal_presence_list_is_one_update_per_member() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let client = offline_client(&dir.path().join("client"));
        let (mut d, events) = driver(&client, &store);
        member_here(&mut d, &store, STALE);

        let list = PresenceSignals {
            presences: vec![
                presence(1, PresenceStatus::Online),
                presence(2, PresenceStatus::Dnd),
            ],
        };
        let envelope = EventEnvelope {
            v: 1,
            kind: "signal.presence".into(),
            community_id: COMMUNITY,
            channel_id: None,
            stream: Stream::Live,
            sequence: None,
            timestamp: 0,
            actor_id: None,
            body: RawValue::from_string(serde_json::to_string(&list).unwrap()).unwrap(),
        };
        let event = Catalogue::SignalPresence(list);
        d.on_event(STALE, ReceivedEvent { envelope, event });

        let mut seen = Vec::new();
        while let Ok(e) = events.try_recv() {
            if let Event::Update { event, .. } = e
                && let Catalogue::SignalPresence(p) = *event
            {
                seen.push(p.presences);
            }
        }
        assert_eq!(
            seen,
            vec![
                vec![presence(1, PresenceStatus::Online)],
                vec![presence(2, PresenceStatus::Dnd)]
            ]
        );
        let cache = d.cache.lock().unwrap();
        assert_eq!(cache[&COMMUNITY].presences.len(), 2);
        drop(cache);
        client.close();
    }

    /// A `presence.list` page as the host answers it.
    fn page(json: &serde_json::Value) -> zaun_community_protocol::client::Response {
        zaun_community_protocol::client::Response {
            request_id: zaun_community_protocol::ids::RequestId::from_bytes([3; 16]),
            kind: "presence.list",
            result: Ok(RawValue::from_string(json.to_string()).unwrap()),
        }
    }

    #[test]
    fn presence_pages_fill_the_cache_with_their_members_and_counts() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("store");
        let client = offline_client(&dir.path().join("client"));
        let (mut d, _events) = driver(&client, &store);
        member_here(&mut d, &store, STALE);
        let id = |n: u8| MemberId::from_bytes([n; 16]);
        let member = |n: u8| {
            serde_json::json!({
                "member_id": id(n), "display_name": format!("m{n}"),
                "role_ids": [], "joined_at": 1
            })
        };
        // An earlier session's presence, gone by now.
        d.cache
            .lock()
            .unwrap()
            .get_mut(&COMMUNITY)
            .unwrap()
            .set_presences(vec![presence(9, PresenceStatus::Idle)]);
        d.presences_page(
            STALE,
            true,
            &page(&serde_json::json!({
                "presences": [presence(1, PresenceStatus::Online)],
                "members": [member(1)],
                "next": id(1), "count": 2, "member_count": 20000
            })),
        );
        d.presences_page(
            STALE,
            false,
            &page(&serde_json::json!({
                "presences": [presence(2, PresenceStatus::Dnd)],
                "members": [member(2)], "count": 2, "member_count": 20000
            })),
        );
        let cache = d.cache.lock().unwrap();
        let c = &cache[&COMMUNITY];
        assert_eq!(
            c.presences.keys().copied().collect::<Vec<_>>(),
            [id(1), id(2)]
        );
        assert!(c.members.contains_key(&id(1)) && c.members.contains_key(&id(2)));
        assert_eq!((c.online_count, c.member_count), (Some(2), Some(20_000)));
        drop(cache);
        client.close();
    }
}
