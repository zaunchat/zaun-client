//! Relay uploads: up, released, answered with the description; failures, give-ups and deadlines leave nothing behind.

use simplex_client::types::model::{SenderDescription, UploadState};

use super::*;

fn released(text: &str) -> UploadState {
    UploadState::Released {
        sender: SenderDescription::new(text.to_owned()),
        expires: Some(1_700_000_000),
    }
}

#[test]
fn a_ready_upload_is_released_and_its_release_answered_with_the_description() {
    let ready = UploadState::Ready { expires: Some(1) };
    assert_eq!(step(Some(Phase::Uploading), ready.clone()), Step::Release);
    assert_eq!(step(Some(Phase::Releasing), ready.clone()), Step::Nothing);
    assert_eq!(
        step(None, ready),
        Step::Nothing,
        "nobody waits: not ours to release"
    );
    let Step::Answer(file) = step(Some(Phase::Releasing), released("party: sender\n")) else {
        panic!("not answered");
    };
    assert_eq!(file.description, "party: sender\n");
    assert_eq!(file.expires_at, Some(1_700_000_000_000));
}

#[test]
fn a_failed_upload_fails_and_a_release_nobody_waits_for_is_taken_back() {
    let failed = UploadState::Failed {
        detail: "no server".into(),
    };
    assert!(matches!(
        step(Some(Phase::Uploading), failed.clone()),
        Step::Fail(_)
    ));
    assert!(matches!(
        step(Some(Phase::Releasing), UploadState::Deleted),
        Step::Fail(_)
    ));
    assert_eq!(step(None, failed), Step::Nothing);
    assert_eq!(step(None, UploadState::Deleted), Step::Nothing);
    assert!(matches!(
        step(None, released("d")),
        Step::Orphan(_, Some(_))
    ));
}

#[test]
fn no_debug_output_shows_a_sender_description() {
    let secret = "party: sender\nsecret-key-material";
    let wire = crate::wire::Wire::Upload {
        name: format!("{RELAY_PREFIX}a"),
        state: released(secret),
    };
    let answer = step(Some(Phase::Releasing), released(secret));
    let orphan = step(None, released(secret));
    for shown in [
        format!("{wire:?}"),
        format!("{answer:?}"),
        format!("{orphan:?}"),
    ] {
        assert!(!shown.contains("secret-key-material"), "{shown}");
    }
}

#[test]
fn relay_names_are_fresh_and_fit_simplex() {
    let a = relay_name().unwrap();
    assert!(a.starts_with(RELAY_PREFIX) && a.len() <= 128);
    assert_ne!(a, relay_name().unwrap());
}

#[cfg(not(target_arch = "wasm32"))]
mod driven {
    use std::path::PathBuf;

    use crossbeam_channel::{Receiver, bounded};
    use zaun_community_protocol::command::attachment::SenderFile;

    use super::*;
    use crate::driver::Request;
    use crate::driver::removed_tests::{driver, offline_client};
    use crate::error::Error;
    use crate::wire::Wire;

    fn staged(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("staged");
        std::fs::write(&path, b"bytes").unwrap();
        path
    }

    fn start(d: &mut Driver, name: &str, staged: PathBuf) -> Receiver<Result<SenderFile>> {
        let (tx, rx) = bounded(1);
        let plan = ChunkPlan::Default;
        d.relay_upload(name.to_owned(), staged, (10_000, plan), None, tx);
        rx
    }

    #[test]
    fn the_driver_answers_the_released_description_and_drops_the_staged_copy() {
        let dir = tempfile::tempdir().unwrap();
        let client = offline_client(&dir.path().join("client"));
        let (mut d, _events) = driver(&client, &dir.path().join("store"));
        let file = staged(dir.path());
        let name = format!("{RELAY_PREFIX}a");
        let rx = start(&mut d, &name, file.clone());
        assert_eq!(d.relays[&name].phase, Phase::Uploading);

        // Another upload's news, or this one's twice, changes nothing.
        d.on_wire(Wire::Upload {
            name: format!("{RELAY_PREFIX}other"),
            state: UploadState::Ready { expires: None },
        });
        d.on_wire(Wire::Upload {
            name: name.clone(),
            state: UploadState::Ready { expires: None },
        });
        assert_eq!(d.relays[&name].phase, Phase::Releasing);
        assert!(rx.try_recv().is_err(), "not answered before the release");

        d.on_wire(Wire::Upload {
            name: name.clone(),
            state: released("party: sender\n"),
        });
        let answered = rx.try_recv().unwrap().unwrap();
        assert_eq!(answered.description, "party: sender\n");
        assert!(d.relays.is_empty() && !file.exists());
        client.close();
    }

    #[test]
    fn download_progress_is_told_once_per_percent_with_its_community() {
        use zaun_community_protocol::command::object::{Attachment, Availability, MediaHints};
        use zaun_community_protocol::ids::{AttachmentId, CommunityId};

        use crate::driver::state::{Delivery, DownloadWait};
        use crate::event::Event;

        let dir = tempfile::tempdir().unwrap();
        let client = offline_client(&dir.path().join("client"));
        let (mut d, events) = driver(&client, &dir.path().join("store"));
        let community = CommunityId::from_bytes([5; 32]);
        let id = AttachmentId::from_bytes([1; 16]);
        let (tx, _rx) = bounded(1);
        let attachment = Attachment {
            attachment_id: id,
            name: "a".into(),
            size: 1_000,
            mime: "a/b".into(),
            sha3_256: vec![0; 32],
            availability: Availability::Relay,
            expires_at: None,
            failure: None,
            media: MediaHints::default(),
        };
        let wait = DownloadWait {
            friend: 3,
            community,
            percent: None,
            attachment,
            to: Delivery::File {
                dest: dir.path().to_owned(),
                reply: tx,
            },
            item: Some(7),
        };
        d.downloads.insert(id, wait);
        let progress = |percent| Wire::FileProgress {
            friend: 3,
            item: 7,
            percent,
        };
        d.on_wire(progress(40));
        d.on_wire(progress(40));
        d.on_wire(progress(41));
        d.on_wire(Wire::FileProgress {
            friend: 3,
            item: 8,
            percent: 50,
        });
        let told: Vec<(CommunityId, u64)> = events
            .try_iter()
            .filter_map(|e| match e {
                Event::DownloadProgress {
                    community,
                    attachment,
                    received,
                    total: 1_000,
                } if attachment == id => Some((community, received)),
                _ => None,
            })
            .collect();
        assert_eq!(told, [(community, 400), (community, 410)]);
        client.close();
    }

    #[test]
    fn a_failure_a_give_up_and_a_deadline_each_free_the_upload() {
        let dir = tempfile::tempdir().unwrap();
        let client = offline_client(&dir.path().join("client"));
        let (mut d, _events) = driver(&client, &dir.path().join("store"));

        let failed = start(&mut d, "zaun-relay/f", staged(dir.path()));
        d.on_wire(Wire::Upload {
            name: "zaun-relay/f".into(),
            state: UploadState::Failed { detail: "x".into() },
        });
        assert!(matches!(failed.try_recv(), Ok(Err(Error::Transfer(_)))));

        let file = staged(dir.path());
        let _gave_up = start(&mut d, "zaun-relay/g", file.clone());
        d.on_request(Request::ForgetRelay("zaun-relay/g".into()));
        assert!(d.relays.is_empty() && !file.exists());

        let late = start(&mut d, "zaun-relay/l", staged(dir.path()));
        d.expire_relays(9_999);
        assert_eq!(d.relays.len(), 1);
        d.expire_relays(10_000);
        assert!(matches!(late.try_recv(), Ok(Err(Error::Timeout(_)))));
        assert!(d.relays.is_empty());
        client.close();
    }
}
