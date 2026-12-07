//! Files: an upload another client made, taken over with its sender description (AdoptUpload) and handed on (ReleaseUpload).

use std::collections::HashMap;

use super::fake::sender_description;
use super::*;
use crate::types::model::{SenderDescription, UploadState};

fn adopt(t: &mut T, name: &str, sender: &str, size: u64) -> Vec<Event> {
    let mut out = t.req(Request::AdoptUpload {
        name: name.into(),
        sender: SenderDescription::new(sender.to_owned()),
        file_name: "AAAA".into(),
        size,
        expires: Some(1_800_000_000),
    });
    out.extend(settle(t));
    out
}

fn give(t: &mut T, friend: i64, name: &str) -> Vec<Event> {
    let mut out = t.req(Request::SendUploaded {
        chat: ChatRef::Direct(friend),
        name: name.into(),
        kind: FileKind::File,
        preview: None,
        duration: None,
        text: "zaun-attachment:x".into(),
    });
    out.extend(settle(t));
    out
}

fn described(t: &T) -> HashMap<ConnId, Vec<String>> {
    let mut by: HashMap<ConnId, Vec<String>> = HashMap::new();
    for (conn, body) in t.e.agent.sent().iter() {
        for m in parse_chat_messages(body).unwrap() {
            if let ChatEvent::MsgFileDescr { file_descr, .. } = m.event {
                by.entry(*conn)
                    .or_default()
                    .push(file_descr.file_descr_text);
            }
        }
    }
    by
}

fn upload_states(out: &[Event]) -> Vec<UploadState> {
    out.iter()
        .filter_map(|e| match e {
            Event::Upload { state, .. } => Some(state.clone()),
            _ => None,
        })
        .collect()
}

fn refused(out: &[Event], why: &str) -> bool {
    out.iter()
        .any(|e| matches!(e, Event::Failed { detail, .. } if detail.contains(why)))
}

#[test]
fn an_adopted_upload_reaches_friends_through_fadd_without_any_upload_here() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let (bob, bob_conn) = t.friend("bob");
    let out = adopt(&mut t, "att", &sender_description(), 10);
    let expires = Some(1_800_000_000);
    assert_eq!(upload_states(&out), [UploadState::Ready { expires }]);
    let out = give(&mut t, bob, "att");
    assert_eq!(
        fake.with(|s| s.uploads.len()),
        0,
        "nothing went up from here"
    );
    assert_eq!(fake.with(|s| s.adds.clone()), [4], "recipients were added");
    assert_eq!(described(&t)[&bob_conn], [format!("{}#5", known())]);
    let offered = messages(&out).into_iter().find_map(|m| match m.body {
        MessageBody::File(media) => Some(media),
        _ => None,
    });
    let media = offered.unwrap();
    assert_eq!((media.name.as_str(), media.size), ("AAAA", 10));
    assert_eq!(media.local, None, "an adopted upload has no copy here");
}

#[test]
fn deleting_an_adopted_upload_takes_it_off_the_servers() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    adopt(&mut t, "att", &sender_description(), 10);
    let out = t.req(Request::DeleteUpload { name: "att".into() });
    assert_eq!(upload_states(&out), [UploadState::Deleted]);
    assert_eq!(fake.with(|s| s.deleted), 1);
}

#[test]
fn adopting_the_same_description_again_keeps_the_upload() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    adopt(&mut t, "att", &sender_description(), 10);
    adopt(&mut t, "att", &sender_description(), 10);
    assert_eq!(fake.with(|s| s.deleted), 0);
}

#[test]
fn an_adopted_upload_is_never_made_again_here() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    adopt(&mut t, "att", &sender_description(), 10);
    let p = put(&t, "a.bin");
    let out = t.req(Request::UploadFile {
        name: "att".into(),
        path: p,
    });
    assert!(
        refused(&out, "an adopted upload is not made here"),
        "{out:?}"
    );
    assert_eq!(fake.with(|s| (s.uploads.len(), s.deleted)), (0, 0));
}

#[test]
fn only_a_sender_description_on_known_servers_that_fits_the_file_is_adopted() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let out = adopt(&mut t, "a", &known(), 10);
    assert!(refused(&out, "not a sender's file description"), "{out:?}");
    let other: XftpServer = "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@x.example.org"
        .parse()
        .unwrap();
    let mut fd = FileDescription::parse(&description(&other)).unwrap();
    fd.party = Party::Sender;
    let out = adopt(&mut t, "b", &encode_description(&fd), 10);
    assert!(refused(&out, "file server not approved"), "{out:?}");
    let mut big = FileDescription::parse(&sender_description()).unwrap();
    big.chunk_size = 4 * 1024 * 1024;
    big.size = 4 * 1024 * 1024;
    big.chunks[0].chunk_size = 4 * 1024 * 1024;
    let out = adopt(&mut t, "c", &encode_description(&big), 10);
    assert!(refused(&out, "does not fit the file"), "{out:?}");
    let out = adopt(&mut t, "d", "not yaml", 10);
    assert!(refused(&out, "bad file description"), "{out:?}");
    assert!(upload_states(&out).is_empty());
}

#[test]
fn a_released_upload_hands_its_sender_description_on_and_stays_on_the_servers() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let (bob, _) = t.friend("bob");
    let p = put(&t, "a.bin");
    t.req(Request::UploadFile {
        name: "mine".into(),
        path: p,
    });
    settle(&mut t);
    let out = t.req(Request::ReleaseUpload {
        name: "mine".into(),
    });
    let [UploadState::Released { sender, expires }] = &upload_states(&out)[..] else {
        panic!("{out:?}");
    };
    assert_eq!(sender.expose(), sender_description());
    assert_eq!(*expires, Some(1_800_000_000));
    assert!(
        !format!("{out:?}").contains(sender.expose()),
        "never printed"
    );
    assert_eq!(fake.with(|s| s.deleted), 0, "left on the servers");
    let out = give(&mut t, bob, "mine");
    assert!(refused(&out, "no upload of that name"), "{out:?}");
    // Another client takes it over.
    let (mut other, fake2) = setup();
    fake2.with(|s| s.description = known());
    let out = adopt(&mut other, "theirs", sender.expose(), 17);
    assert!(matches!(
        upload_states(&out)[..],
        [UploadState::Ready { .. }]
    ));
}

#[test]
fn a_stopped_clients_adopted_upload_is_released_from_its_store() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    adopt(&mut t, "att", &sender_description(), 10);
    adopt(&mut t, "other", &sender_description(), 10);
    let T { e, dir, .. } = t;
    drop(e);
    let builder = || crate::Client::builder(&dir.0).key(KEY);
    assert_eq!(builder().stored_uploads().unwrap().len(), 2);
    let released = builder()
        .release_stored_uploads(&["att", "never-made"])
        .unwrap();
    assert_eq!(released, ["att"]);
    assert_eq!(builder().stored_uploads().unwrap(), ["other"]);
    assert_eq!(fake.with(|s| s.deleted), 0, "left on the servers");
    // Without a store there is nothing to release.
    let empty = std::env::temp_dir().join("sxc-offline-release-no-store");
    let none = crate::Client::builder(&empty).key(KEY);
    assert!(none.release_stored_uploads(&["att"]).unwrap().is_empty());
    assert!(!empty.exists());
}
