//! A member removed while this client was away hears it on its next session: a welcome
//! without the binding then `member.removed`, or an uncorrelated `BANNED`. Either way the
//! community goes as a live removal takes it, never as a disconnect.

use serde_json::{Map, json};
use zaun_community_protocol::client::{ClientEvent, ProtocolError, ReceivedEvent, VerifiedWelcome};
use zaun_community_protocol::crypto::SecretKey;
use zaun_community_protocol::envelope::{ErrorBody, EventEnvelope, Stream};
use zaun_community_protocol::event::{Event as Catalogue, Parsed, RemovalReason};
use zaun_community_protocol::ids::{Challenge, Incarnation};

use super::removed_tests::{COMMUNITY, HOST, STALE, driver, member_here, offline_client};
use crate::event::Event;
use crate::store::Store;

fn welcome_without_binding() -> ClientEvent {
    ClientEvent::Welcome(Box::new(VerifiedWelcome {
        version: 1,
        host_id: HOST,
        host_public_key: SecretKey::generate().unwrap().public_key(),
        host_challenge: Challenge::from_bytes([1; 32]),
        incarnation: Incarnation::from_bytes([1; 16]),
        capabilities: Vec::new(),
        limits: Map::new(),
        binding: None,
        community: None,
        attachments: None,
        voice: None,
    }))
}

/// `member.removed` as the host says it again after that welcome (no actor).
fn removed_again(reason: &str) -> ReceivedEvent {
    let body = json!({ "reason": { "t": reason } });
    let Ok(Parsed::Known(event)) = Catalogue::parse("member.removed", &body.to_string()) else {
        panic!("member.removed did not parse");
    };
    ReceivedEvent {
        envelope: EventEnvelope {
            v: 1,
            kind: "member.removed".into(),
            community_id: COMMUNITY,
            channel_id: None,
            stream: Stream::Live,
            sequence: None,
            timestamp: 1_700_000_000_000,
            actor_id: None,
            body: serde_json::value::to_raw_value(&body).unwrap(),
        },
        event,
    }
}

#[test]
fn a_welcome_without_the_binding_waits_quietly_for_the_reason_then_forgets() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    // Resumed after a restart: its session expected the binding (`member_here` leaves the
    // session's binding out, as the host's welcome then says).
    member_here(&mut d, &store, STALE);

    // What the host sent at the kick, queued while away, is dropped before the welcome.
    d.on_session(STALE, ClientEvent::ProtocolError(ProtocolError::NotReady));
    d.on_session(STALE, welcome_without_binding());
    assert!(d.links[&STALE].unbound);
    assert!(
        events.try_recv().is_err(),
        "no warning, no disconnect, no ready"
    );

    d.on_event(STALE, removed_again("kicked"));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Removed {
            community: COMMUNITY,
            reason: RemovalReason::Kicked
        })
    ));
    assert!(events.try_recv().is_err());
    assert!(d.links.is_empty() && d.cache.lock().unwrap().is_empty());
    assert!(Store::new(&store).load_all().is_empty());
    client.close();
}

#[test]
fn an_uncorrelated_banned_forgets_the_community_and_other_errors_only_warn() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &store);
    member_here(&mut d, &store, STALE);

    let busy: ErrorBody =
        serde_json::from_value(json!({ "code": "BUSY", "message": "busy" })).unwrap();
    d.on_session(
        STALE,
        ClientEvent::ProtocolError(ProtocolError::UncorrelatedError(busy)),
    );
    assert!(matches!(events.try_recv(), Ok(Event::Warning(_))));
    assert!(d.cache.lock().unwrap().contains_key(&COMMUNITY));

    // Before any welcome, as the host may send it first.
    let banned = ProtocolError::UncorrelatedError(ErrorBody::banned());
    d.on_session(STALE, ClientEvent::ProtocolError(banned));
    assert!(matches!(
        events.try_recv(),
        Ok(Event::Removed {
            community: COMMUNITY,
            reason: RemovalReason::Banned
        })
    ));
    assert!(d.links.is_empty() && d.cache.lock().unwrap().is_empty());
    let saved = Store::new(&store);
    assert!(saved.load_all().is_empty() && saved.load_key(&COMMUNITY, "member.key").is_err());

    // The welcome and `member.removed` that follow find nothing left to act on.
    d.on_session(STALE, welcome_without_binding());
    d.on_event(STALE, removed_again("banned"));
    assert!(events.try_recv().is_err());
    client.close();
}
