//! What reaches the driver: a relay upload's news only, and a download's progress.

use simplex_client::{Delivery, Media, MessageAuthor, SenderDescription};

use super::*;

fn received_file(state: FileState) -> ChatMessage {
    ChatMessage {
        id: 7,
        chat: ChatRef::Direct(3),
        author: MessageAuthor::Friend,
        body: MessageBody::File(Media {
            name: "a.bin".into(),
            size: 1_000,
            preview: None,
            duration: None,
            caption: "zaun-attachment:x".into(),
            local: None,
            state,
        }),
        at: 0,
        delivery: Delivery::Delivered,
        unread: false,
        reply: None,
        reactions: Vec::new(),
        edited: false,
        mentions: Vec::new(),
        timed: None,
        link: None,
        forwarded: false,
        live: false,
    }
}

#[test]
fn a_received_files_percent_is_progress() {
    let m = received_file(FileState::Receiving { percent: 42 });
    assert_eq!(
        file_update(&m),
        Wire::FileProgress {
            friend: 3,
            item: 7,
            percent: 42
        }
    );
    // Sending is this client's own file going up: not a download.
    let mut mine = received_file(FileState::Sending { percent: 42 });
    mine.author = MessageAuthor::Me;
    assert_eq!(
        file_update(&mine),
        Wire::FileSendProgress {
            friend: 3,
            caption: "zaun-attachment:x".into(),
            percent: 42,
            size: 1_000
        }
    );
}

#[test]
fn only_relay_uploads_reach_the_driver() {
    let ready = UploadState::Ready { expires: None };
    let ours = format!("{RELAY_PREFIX}abc");
    assert_eq!(
        upload(ours.clone(), ready.clone()),
        Wire::Upload {
            name: ours,
            state: ready.clone()
        }
    );
    assert_eq!(upload("the-apps-own".into(), ready), Wire::Ignored);
    let reclaimed = UploadState::Released {
        sender: SenderDescription::new("d".into()),
        expires: None,
    };
    assert_eq!(upload("zaun-reclaim/x".into(), reclaimed), Wire::Ignored);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_raw_upload_event_is_classified() {
    let raw = simplex_client::Event::Raw(simplex_client::types::Event::Upload {
        name: format!("{RELAY_PREFIX}abc"),
        state: UploadState::Deleted,
    });
    assert!(matches!(classify(raw), Wire::Upload { .. }));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_relay_uploads_progress_reaches_the_driver_and_no_other_uploads() {
    let raw = |name: String| {
        classify(simplex_client::Event::Raw(
            simplex_client::types::Event::UploadProgress {
                name,
                sent: 5,
                total: 10,
            },
        ))
    };
    let ours = format!("{RELAY_PREFIX}abc");
    assert_eq!(
        raw(ours.clone()),
        Wire::UploadProgress {
            name: ours,
            sent: 5,
            total: 10
        }
    );
    assert_eq!(raw("the-apps-own".into()), Wire::Ignored);
}
