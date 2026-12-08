//! Upload progress reaches the caller who waits: a relay upload's until it is up, a kept upload's for its own friend only.

use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, bounded, unbounded};
use simplex_client::types::model::UploadState;
use zaun_community_protocol::command::attachment::caption;
use zaun_community_protocol::ids::AttachmentId;

use crate::driver::Driver;
use crate::driver::Request;
use crate::driver::removed_tests::{driver, offline_client};
use crate::driver::state::UploadWait;
use crate::wire::{RELAY_PREFIX, Wire};

fn staged(dir: &Path) -> PathBuf {
    let path = dir.join("staged");
    std::fs::write(&path, b"bytes").unwrap();
    path
}

fn with_driver(test: impl FnOnce(&mut Driver, &Path)) {
    let dir = tempfile::tempdir().unwrap();
    let client = offline_client(&dir.path().join("client"));
    let (mut d, _events) = driver(&client, &dir.path().join("store"));
    test(&mut d, dir.path());
    client.close();
}

fn told(rx: &Receiver<(u64, u64)>) -> Vec<(u64, u64)> {
    rx.try_iter().collect()
}

#[test]
fn a_relay_uploads_progress_goes_to_its_caller_until_it_is_up() {
    with_driver(|d, dir| {
        let name = format!("{RELAY_PREFIX}p");
        let (progress, rx) = unbounded();
        let (tx, _answer) = bounded(1);
        let plan = simplex_client::types::model::ChunkPlan::Streaming;
        d.relay_upload(
            name.clone(),
            staged(dir),
            (10_000, plan),
            Some(progress),
            tx,
        );
        let at = |sent| Wire::UploadProgress {
            name: name.clone(),
            sent,
            total: 100,
        };
        d.on_wire(at(0));
        d.on_wire(Wire::UploadProgress {
            name: format!("{RELAY_PREFIX}other"),
            sent: 7,
            total: 9,
        });
        d.on_wire(at(100));
        d.on_wire(Wire::Upload {
            name: name.clone(),
            state: UploadState::Ready { expires: None },
        });
        d.on_wire(at(100));
        assert_eq!(told(&rx), [(0, 100), (100, 100)], "nothing once releasing");
        d.on_request(Request::ForgetRelay(name));
        assert!(rx.recv().is_err(), "forgotten: the channel closes");
    });
}

#[test]
fn a_kept_uploads_share_sent_goes_to_its_caller_as_bytes_of_the_file() {
    with_driver(|d, dir| {
        let id = AttachmentId::from_bytes([1; 16]);
        let (progress, rx) = unbounded();
        let (reply, _answer) = bounded(1);
        let wait = UploadWait {
            friend: 3,
            staged: staged(dir),
            progress: Some(progress),
            reply,
        };
        d.uploads.insert(id, wait);
        let sent = |friend, percent| Wire::FileSendProgress {
            friend,
            caption: caption(id),
            percent,
            size: 1_000,
        };
        d.on_wire(sent(3, 40));
        d.on_wire(sent(4, 50));
        d.on_wire(Wire::FileSendProgress {
            friend: 3,
            caption: "not an attachment".into(),
            percent: 60,
            size: 1_000,
        });
        d.on_wire(sent(3, 100));
        assert_eq!(told(&rx), [(400, 1_000), (1_000, 1_000)]);
    });
}
