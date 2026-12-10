//! Rate limits in the driver, against a fake host's refusals: a held command waits in the
//! client and goes in order once its hold passes, a long hold answers at once, background
//! reading waits quietly, the welcome's budgets pace what would be refused, and a closed
//! connection ends the wait.

use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, bounded};
use serde_json::json;
use zaun_community_protocol::client::{ClientEvent, Response};
use zaun_community_protocol::envelope::{RateCategory, RateScope};
use zaun_community_protocol::error_code::ErrorCode;
use zaun_community_protocol::ids::{ChannelId, RequestId};

use super::removed_tests::{COMMUNITY, STALE, driver, member_here, offline_client};
use super::run::Driver;
use super::state::{Request, SendFn};
use crate::error::Result;
use crate::event::Event;
use crate::rate::{RateHold, RateReason};

const GENERAL: ChannelId = ChannelId::from_bytes([1; 16]);

pub(super) type Log = Arc<Mutex<Vec<&'static str>>>;

/// Asks the driver for `kind` in `channel`; the fake session logs `name` when it is sent.
pub(super) fn ask(
    d: &mut Driver,
    log: &Log,
    kind: &'static str,
    channel: Option<ChannelId>,
    name: &'static str,
) -> Receiver<Result<Response>> {
    let (reply, rx) = bounded(1);
    let log = Arc::clone(log);
    let send: SendFn = Box::new(move |_, _| {
        let mut l = log.lock().unwrap();
        l.push(name);
        Ok(RequestId::from_bytes([u8::try_from(l.len()).unwrap(); 16]))
    });
    d.on_request(Request::Command {
        community: COMMUNITY,
        kind,
        channel,
        send,
        reply,
    });
    rx
}

/// The host refuses request `id` (`kind`) for now with `error`, resent at `retry_at`.
pub(super) fn refuse(
    d: &mut Driver,
    id: RequestId,
    kind: &'static str,
    error: serde_json::Value,
    at: u64,
) {
    d.on_session(
        STALE,
        ClientEvent::Retrying {
            request_id: id,
            kind,
            error: serde_json::from_value(error).unwrap(),
            retry_at_ms: at,
        },
    );
}

pub(super) fn limited(
    scope: &str,
    category: &str,
    reason: Option<&str>,
    ms: u64,
) -> serde_json::Value {
    json!({ "code": "RATE_LIMITED", "message": "rate limited", "retry_after_ms": ms,
            "scope": scope, "category": category, "reason": reason })
}

pub(super) fn holds_told(events: &Receiver<Event>) -> (Vec<RateHold>, Vec<RateHold>) {
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for e in events.try_iter() {
        match e {
            Event::RateLimited(h) => on.push(h),
            Event::RateLimitCleared(h) => off.push(h),
            _ => {}
        }
    }
    (on, off)
}

pub(super) fn sent(log: &Log) -> Vec<&'static str> {
    log.lock().unwrap().clone()
}

#[test]
fn a_held_command_waits_in_the_client_and_goes_in_order_once_the_hold_passes() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let (log, now) = (Log::default(), d.now());
    let refused = RequestId::from_bytes([200; 16]);
    let error = limited("member", "messages", Some("duplicate"), 5_000);
    refuse(&mut d, refused, "message.edit", error, now + 5_000);

    let a = ask(&mut d, &log, "message.delete", Some(GENERAL), "a");
    let b = ask(&mut d, &log, "message.delete", Some(GENERAL), "b");
    ask(&mut d, &log, "reaction.add", Some(GENERAL), "c");
    assert_eq!(sent(&log), ["c"], "another budget is not held");
    let (on, _) = holds_told(&events);
    assert_eq!(on.len(), 1, "one hold, told once");
    assert_eq!(on[0].scope, RateScope::Member);
    assert_eq!(on[0].category, Some(RateCategory::Messages));
    assert_eq!(on[0].reason, Some(RateReason::Duplicate));
    assert_eq!(d.rate.view.lock().unwrap().len(), 1);

    d.rate_tick(now + 4_000);
    assert_eq!(sent(&log), ["c"], "nothing goes while held");
    d.rate_tick(now + 5_300);
    assert_eq!(sent(&log), ["c", "a", "b"], "in the order asked, each once");
    assert!(
        a.try_recv().is_err() && b.try_recv().is_err(),
        "they wait for the host now"
    );
    let (_, off) = holds_told(&events);
    assert_eq!(off.len(), 1);
    assert!(d.rate.view.lock().unwrap().is_empty());
    client.close();
}

#[test]
fn a_hold_longer_than_a_caller_waits_is_answered_at_once_with_its_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let (log, now) = (Log::default(), d.now());
    let error = limited("member", "messages", Some("cooldown"), 240_000);
    refuse(
        &mut d,
        RequestId::from_bytes([200; 16]),
        "message.send",
        error,
        now + 240_000,
    );
    let rx = ask(&mut d, &log, "message.edit", Some(GENERAL), "late");
    let answer = rx.try_recv().unwrap().unwrap();
    let body = answer.result.unwrap_err();
    assert_eq!(body.code, ErrorCode::RateLimited);
    assert!(body.extras.retry_after_ms.unwrap() > 200_000);
    assert_eq!(body.extras.reason.unwrap().as_str(), "cooldown");
    assert!(sent(&log).is_empty(), "never sent after its caller gave up");
    client.close();
}

#[test]
fn background_reading_waits_behind_an_overload_without_telling_the_application() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let (log, now) = (Log::default(), d.now());
    let error = limited("host", "history", Some("overload"), 2_000);
    refuse(
        &mut d,
        RequestId::from_bytes([200; 16]),
        "message.history",
        error,
        now + 2_000,
    );
    ask(&mut d, &log, "message.history", Some(GENERAL), "page");
    ask(&mut d, &log, "message.send", Some(GENERAL), "post");
    assert_eq!(sent(&log), ["post"], "messages keep going");
    let (on, _) = holds_told(&events);
    assert!(
        on.is_empty(),
        "background holds are not the application's to show"
    );
    // Background goes behind user actions, spread over a few seconds.
    d.rate_tick(now + 2_000 + 3_100);
    assert_eq!(sent(&log), ["post", "page"]);
    client.close();
}

#[test]
fn the_welcome_budgets_pace_commands_the_host_would_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let limits = json!({ "rate": { "reactions": [3, 60000], "scale_pct": 100 } });
    let serde_json::Value::Object(limits) = limits else {
        unreachable!()
    };
    d.rate
        .pacers
        .entry(COMMUNITY)
        .or_default()
        .configure(&limits);
    let log = Log::default();
    for name in ["r1", "r2", "r3"] {
        ask(&mut d, &log, "reaction.add", Some(GENERAL), name);
    }
    assert_eq!(sent(&log), ["r1", "r2"], "90 % of a burst of 3");
    let (on, _) = holds_told(&events);
    assert_eq!(on.len(), 1);
    assert_eq!((on[0].scope, on[0].reason), (RateScope::Member, None));
    assert_eq!(on[0].command, "reaction.add");
    client.close();
}

#[test]
fn a_closed_connection_answers_what_waited_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &dir.path().join("store"));
    member_here(&mut d, &dir.path().join("store"), STALE);
    let (log, now) = (Log::default(), d.now());
    let error = limited("member", "reactions", None, 3_000);
    refuse(
        &mut d,
        RequestId::from_bytes([200; 16]),
        "reaction.add",
        error,
        now + 3_000,
    );
    let rx = ask(&mut d, &log, "reaction.add", None, "held");
    d.closed(STALE);
    assert!(matches!(rx.try_recv(), Ok(Err(crate::Error::Closed))));
    assert!(sent(&log).is_empty());
    client.close();
}
