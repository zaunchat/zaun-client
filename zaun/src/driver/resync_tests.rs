//! `RESYNC_REQUIRED`: a refused stream restarts from the next snapshot (the member cursor at
//! its smallest `as_of_member_seq`, a channel's at its `head_seq`); one the snapshot no longer
//! lists is dropped; flags that come while a snapshot runs wait for the next; an ordinary
//! snapshot moves no cursor.

use serde_json::json;
use zaun_community_protocol::client::{CursorTable, ExpectedHost};
use zaun_community_protocol::command::object::Stream;
use zaun_community_protocol::command::sync::SnapshotPage;
use zaun_community_protocol::ids::{ChannelId, HostId};

use super::connect::session;
use super::resync::Resync;

const GENERAL: ChannelId = ChannelId::from_bytes([1; 16]);
const GONE: ChannelId = ChannelId::from_bytes([2; 16]);
const OTHER: ChannelId = ChannelId::from_bytes([3; 16]);

/// A session's cursors at member 41, `GENERAL` 12, `GONE` 5 and `OTHER` 7.
fn cursors() -> zaun_community_protocol::client::Session {
    let mut s = session(ExpectedHost::Id(HostId::from_bytes([7; 32])), |_| {});
    let c: &mut CursorTable = s.cursors_mut();
    c.set_member(41);
    c.set_channel(GENERAL, 12);
    c.set_channel(GONE, 5);
    c.set_channel(OTHER, 7);
    s
}

fn channel(id: ChannelId, head: u64) -> serde_json::Value {
    json!({
        "channel_id": id.to_b64(), "kind": { "t": "text" }, "name": "general",
        "parent_id": null, "position": 0, "slowmode_s": 0, "locked": false,
        "retention": { "max_age_s": null, "max_count": null }, "sync_with_parent": false,
        "history": { "t": "since_joined" }, "history_rev": 0,
        "distribution": { "t": "direct_simplex" }, "overrides": [], "head_seq": head,
    })
}

fn page(as_of: u64, items: Vec<serde_json::Value>) -> SnapshotPage {
    serde_json::from_value(json!({ "as_of_member_seq": as_of, "items": items })).unwrap()
}

#[test]
fn a_refused_channel_restarts_at_its_head_and_one_no_longer_listed_is_dropped() {
    let mut s = cursors();
    let mut r = Resync::default();
    r.flag(Stream::Channel, Some(GENERAL));
    r.flag(Stream::Channel, Some(GONE));
    r.start();
    r.page(&page(90, vec![channel(GENERAL, 900), channel(OTHER, 700)]));
    let (channels, any) = r.finish(s.cursors_mut());
    assert_eq!((channels, any), (vec![GENERAL], true));
    let c = s.cursors();
    assert_eq!(c.channel(&GENERAL), Some(900));
    assert_eq!(c.channel(&GONE), None, "no longer visible: not tracked");
    assert_eq!(c.channel(&OTHER), Some(7), "not refused: left alone");
    assert_eq!(c.member(), 41, "the member stream was not refused");
}

#[test]
fn a_refused_member_stream_restarts_at_the_snapshots_oldest_page() {
    let mut s = cursors();
    let mut r = Resync::default();
    r.flag(Stream::Member, None);
    r.start();
    r.page(&page(500, Vec::new()));
    r.page(&page(480, vec![channel(GENERAL, 900)]));
    assert_eq!(r.finish(s.cursors_mut()), (Vec::new(), true));
    assert_eq!(s.cursors().member(), 480);
    assert_eq!(s.cursors().channel(&GENERAL), Some(12));
}

#[test]
fn a_flag_that_comes_while_a_snapshot_runs_waits_for_the_next() {
    let mut s = cursors();
    let mut r = Resync::default();
    // A reconnection's snapshot is running when the host refuses GENERAL: the page that
    // lists it may have gone by already.
    r.start();
    r.page(&page(90, vec![channel(GENERAL, 900)]));
    r.flag(Stream::Channel, Some(GENERAL));
    assert_eq!(r.finish(s.cursors_mut()), (Vec::new(), false));
    assert_eq!(s.cursors().channel(&GENERAL), Some(12));
    assert!(r.pending(), "the next snapshot restarts it");

    r.start();
    assert!(!r.pending());
    r.page(&page(95, vec![channel(GENERAL, 950)]));
    assert_eq!(r.finish(s.cursors_mut()), (vec![GENERAL], true));
    assert_eq!(s.cursors().channel(&GENERAL), Some(950));
}

#[test]
fn an_ordinary_snapshot_moves_no_cursor() {
    let mut s = cursors();
    let mut r = Resync::default();
    r.start();
    r.page(&page(500, vec![channel(GENERAL, 900)]));
    assert_eq!(r.finish(s.cursors_mut()), (Vec::new(), false));
    assert_eq!(s.cursors().member(), 41);
    assert_eq!(s.cursors().channel(&GENERAL), Some(12));
}
