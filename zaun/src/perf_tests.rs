//! In-process timings of the client's hot paths: a large snapshot into the cache, a burst of
//! host events through the driver, and the object handles' cache reads over a large community.
//! Ignored by default; run with
//! `cargo test -p zaun-client --release --lib perf_ -- --ignored --nocapture --test-threads 1`.
#![allow(clippy::disallowed_methods, reason = "a timing reads the real clock")]

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zaun_community_protocol::bits::Permissions;
use zaun_community_protocol::client::ReceivedEvent;
use zaun_community_protocol::command::object::{Channel, Member, Role};
use zaun_community_protocol::command::sync::SnapshotPage;
use zaun_community_protocol::envelope::{EventEnvelope, Stream};
use zaun_community_protocol::event::{Event, Parsed};
use zaun_community_protocol::ids::{ChannelId, CommunityId, MemberId, RoleId};

use crate::cache::CommunityData;

const COMMUNITY: CommunityId = CommunityId::from_bytes([9; 32]);
const MEMBERS: u32 = 10_000;
const CHANNELS: u32 = 500;
const ROLES: u32 = 100;

fn id16(kind: u8, n: u32) -> [u8; 16] {
    let mut b = [kind; 16];
    b[12..].copy_from_slice(&n.to_be_bytes());
    b
}

fn member_id(n: u32) -> MemberId {
    MemberId::from_bytes(id16(1, n))
}

fn channel_id(n: u32) -> ChannelId {
    ChannelId::from_bytes(id16(2, n))
}

fn role_id(n: u32) -> RoleId {
    RoleId::from_bytes(id16(3, n))
}

fn channel_json(n: u32) -> Value {
    let overrides = json!([{ "target": { "t": "role", "c": role_id(n % ROLES).to_b64() },
        "allow": "0", "deny": Permissions::SEND_MESSAGES.bits().to_string() }]);
    json!({
        "channel_id": channel_id(n).to_b64(), "kind": { "t": "text" },
        "name": format!("channel-{n}"), "topic": "a topic of moderate length for each channel",
        "parent_id": null, "position": n, "slowmode_s": 0, "locked": false,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "since_joined" }, "history_rev": 0,
        "distribution": { "t": "direct_simplex" }, "overrides": overrides,
    })
}

fn role_json(n: u32) -> Value {
    json!({
        "role_id": role_id(n).to_b64(), "name": format!("role-{n}"), "color": null,
        "hoist": false, "mentionable": false, "position": n + 1,
        "permissions": (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES).bits().to_string(),
    })
}

fn member_json(n: u32) -> Value {
    let roles: Vec<String> = (0..3).map(|r| role_id((n + r) % ROLES).to_b64()).collect();
    json!({
        "member_id": member_id(n).to_b64(), "display_name": format!("member number {n}"),
        "role_ids": roles, "joined_at": 1_700_000_000_000u64 + u64::from(n),
    })
}

fn event(kind: &str, body: &Value) -> Event {
    match Event::parse(kind, &body.to_string()) {
        Ok(Parsed::Known(e)) => e,
        _ => panic!("{kind} did not parse"),
    }
}

/// A community with `MEMBERS` members, `CHANNELS` channels and `ROLES` roles.
fn large() -> CommunityData {
    let mut c = CommunityData::new(COMMUNITY, member_id(0), false);
    let everyone = json!({
        "role_id": RoleId::EVERYONE.to_b64(), "name": "@everyone", "color": null,
        "hoist": false, "mentionable": false, "position": 0,
        "permissions": (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES).bits().to_string(),
    });
    let everyone: Role = serde_json::from_value(everyone).unwrap();
    c.roles.insert(RoleId::EVERYONE, everyone);
    for n in 0..ROLES {
        let r: Role = serde_json::from_value(role_json(n)).unwrap();
        c.roles.insert(r.role_id, r);
    }
    for n in 0..CHANNELS {
        let ch: Channel = serde_json::from_value(channel_json(n)).unwrap();
        c.channels.insert(ch.channel_id, ch);
    }
    for n in 0..MEMBERS {
        let m: Member = serde_json::from_value(member_json(n)).unwrap();
        c.members.insert(m.member_id, m);
    }
    c.name = "Large".into();
    c.loaded = true;
    c
}

fn report(what: &str, n: u32, took: Duration) {
    let per = took.as_secs_f64() * 1e6 / f64::from(n.max(1));
    eprintln!(
        "PERF {what:<44} {n:>6} x  total {:>9.2} ms  per {per:>10.2} us",
        took.as_secs_f64() * 1e3
    );
}

fn time<T>(what: &str, n: u32, mut f: impl FnMut(u32) -> T) {
    let start = Instant::now();
    for i in 0..n {
        std::hint::black_box(f(i));
    }
    report(what, n, start.elapsed());
}

#[test]
#[ignore = "a timing, not a check: run with --ignored --nocapture"]
fn perf_cache_snapshot_and_events() {
    // Snapshot pages as the host sends them (100 items each), decoded and absorbed.
    let pages: Vec<String> = (0..CHANNELS / 100)
        .map(|p| {
            let items: Vec<Value> = (p * 100..(p + 1) * 100).map(channel_json).collect();
            json!({ "as_of_member_seq": 1, "items": items }).to_string()
        })
        .chain(std::iter::once({
            let items: Vec<Value> = (0..ROLES).map(role_json).collect();
            json!({ "as_of_member_seq": 1, "items": items }).to_string()
        }))
        .collect();
    let start = Instant::now();
    let mut c = CommunityData::new(COMMUNITY, member_id(0), false);
    for p in &pages {
        let page: SnapshotPage = serde_json::from_str(p).unwrap();
        for item in page.items {
            c.absorb(item);
        }
    }
    report(
        "snapshot: decode + absorb 600 items",
        CHANNELS + ROLES,
        start.elapsed(),
    );
    assert_eq!(c.channels.len(), CHANNELS as usize);

    let joined: Vec<Event> = (0..MEMBERS)
        .map(|n| event("member.joined", &member_json(n)))
        .collect();
    let start = Instant::now();
    for e in &joined {
        c.apply(e);
    }
    report("cache.apply member.joined", MEMBERS, start.elapsed());

    let big = large();
    time("CommunityData clone (10k members)", 50, |_| big.clone());
    time("permissions(member, channel)", 10_000, |i| {
        big.can(
            &member_id(i % MEMBERS),
            Some(&channel_id(i % CHANNELS)),
            Permissions::SEND_MESSAGES,
            0,
        )
    });
    // What the JS build's `community()` does before `JSON.parse`: the cache as a JSON text.
    let text = serde_json::to_value(&big).unwrap().to_string();
    eprintln!("PERF community JSON (10k members) is {} bytes", text.len());
    time("community -> Value -> JSON text", 20, |_| {
        serde_json::to_value(&big).unwrap().to_string()
    });
    time("community -> JSON text directly", 20, |_| {
        serde_json::to_string(&big).unwrap()
    });
    if let Some(path) = std::env::var_os("ZAUN_PERF_JSON") {
        std::fs::write(path, &text).unwrap();
    }
    time("role.deleted over 10k members", 20, |i| {
        let mut c = big.clone();
        c.apply(&event(
            "role.deleted",
            &json!({ "role_id": role_id(i).to_b64() }),
        ));
        c
    });
}

/// A client on a relay that is never reached (nothing is dialled: it has no communities).
fn offline_client(dir: &std::path::Path) -> crate::Client {
    crate::Client::builder(dir)
        .name("perf")
        .key("zaun-client-perf-test-only")
        .relay("smp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@127.0.0.1:1")
        .log(std::io::sink())
        .start()
        .unwrap()
}

#[test]
#[ignore = "a timing, not a check: run with --ignored --nocapture"]
fn perf_object_reads_over_a_large_community() {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(dir.path());
    client.with_cache(|cache| cache.insert(COMMUNITY, large()));
    let community = client.community(COMMUNITY);
    let me = community.me().unwrap();

    time("community.name()", 200, |_| community.name());
    time("community.is_owner()", 200, |_| community.is_owner());
    time("member.display_name()", 200, |i| {
        community.member(member_id(i)).display_name()
    });
    time("member.can(SEND, channel)", 200, |i| {
        me.can(
            Permissions::SEND_MESSAGES,
            Some(&community.channel(channel_id(i))),
        )
    });
    time("member.roles()", 200, |i| {
        community.member(member_id(i)).roles()
    });
    time("channel.name()", 200, |i| {
        community.channel(channel_id(i)).name()
    });
    time("community.channels() (500)", 20, |_| community.channels());
    time("community.channel_by_name (500)", 5, |i| {
        community.channel_by_name(&format!("channel-{}", 400 + i))
    });
    time("community.members() (10k)", 20, |_| community.members());
    time("community.roles() (100)", 20, |_| community.roles());
    let members = community.members();
    time("display_name of the first 1000 members", 1, |_| {
        members
            .iter()
            .take(1000)
            .map(crate::Member::display_name)
            .count()
    });
    client.close();
}

#[test]
#[ignore = "a timing, not a check: run with --ignored --nocapture"]
fn perf_driver_event_burst() {
    use crate::driver::{Driver, Shares};
    use crate::store::Store;

    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let shares = Shares {
        cache: std::sync::Arc::default(),
        pins: crate::pins::Book::default(),
        voice: crate::voice::Routes::default(),
        stats: std::sync::Arc::default(),
        outbox: std::sync::Arc::default(),
        rate: std::sync::Arc::default(),
        e2ee: crate::e2ee::Shared::default(),
    };
    shares.cache.lock().unwrap().insert(COMMUNITY, large());
    let cache = std::sync::Arc::clone(&shares.cache);
    let (out, events) = crossbeam_channel::unbounded();
    let mut driver = Driver::new(
        client.simplex().clone(),
        Store::new(&dir.path().join("driver")),
        shares,
        out,
        60_000,
    );
    let envelope = |kind: &str, channel: Option<ChannelId>, seq: u64, body: &Value| EventEnvelope {
        v: 1,
        kind: kind.to_owned(),
        community_id: COMMUNITY,
        channel_id: channel,
        stream: if channel.is_some() {
            Stream::Channel
        } else {
            Stream::Member
        },
        sequence: Some(seq),
        timestamp: 1_700_000_000_000,
        actor_id: Some(member_id(1)),
        body: serde_json::value::to_raw_value(body).unwrap(),
    };
    let n = 10_000u32;
    let messages: Vec<ReceivedEvent> = (0..n)
        .map(|i| {
            let body = json!({
                "message_id": MemberId::from_bytes(id16(4, i)).to_b64(),
                "author_id": member_id(i % MEMBERS).to_b64(),
                "content": "a message of a typical length, a sentence or two of chat text",
                "mentions": { "members": [], "roles": [], "everyone": false },
            });
            ReceivedEvent {
                envelope: envelope("message.created", Some(channel_id(0)), u64::from(i), &body),
                event: event("message.created", &body),
            }
        })
        .collect();
    let start = Instant::now();
    for e in messages {
        driver.on_event(7, e);
    }
    report("driver.on_event message.created", n, start.elapsed());
    let start = Instant::now();
    let mut seen = 0;
    while let Ok(e) = events.try_recv() {
        std::hint::black_box(client.wrap(e));
        seen += 1;
    }
    report("client.wrap the burst", seen, start.elapsed());

    let updates: Vec<ReceivedEvent> = (0..n)
        .map(|i| {
            let body = member_json(i % MEMBERS);
            ReceivedEvent {
                envelope: envelope("member.updated", None, u64::from(i), &body),
                event: event("member.updated", &body),
            }
        })
        .collect();
    let start = Instant::now();
    for e in updates {
        driver.on_event(7, e);
    }
    report("driver.on_event member.updated", n, start.elapsed());
    assert_eq!(
        cache.lock().unwrap()[&COMMUNITY].members.len(),
        MEMBERS as usize
    );
    drop(driver);
    client.close();
}

#[test]
#[ignore = "a timing, not a check: run with --ignored --nocapture"]
fn perf_copies_for_js_whole_and_without_members() {
    // What `raw.community(id)` serializes on every read after an event, against
    // `raw.communityInfo(id)` and `raw.members(id, [one])` (the JS side's JSON.parse comes on
    // top of each, in proportion to the text).
    let mut c = large();
    for n in MEMBERS..MEMBERS * 2 {
        let m: Member = serde_json::from_value(member_json(n)).unwrap();
        c.members.insert(m.member_id, m);
    }
    let n = 20;
    let whole = serde_json::to_string(&serde_json::to_value(&c).unwrap()).unwrap();
    time("whole community (20 000 members) to JSON", n, |_| {
        serde_json::to_string(&serde_json::to_value(&c).unwrap()).unwrap()
    });
    let members = std::mem::take(&mut c.members);
    let info = serde_json::to_string(&serde_json::to_value(&c).unwrap()).unwrap();
    time("community without members to JSON", n, |_| {
        serde_json::to_string(&serde_json::to_value(&c).unwrap()).unwrap()
    });
    c.members = members;
    time("one member to JSON", 1_000, |i| {
        serde_json::to_string(&c.members[&member_id(i)]).unwrap()
    });
    eprintln!(
        "PERF text: whole {} KiB, without members {} KiB",
        whole.len() / 1024,
        info.len() / 1024
    );
}
