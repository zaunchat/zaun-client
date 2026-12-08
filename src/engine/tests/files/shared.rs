//! Files: a file put up once for many friends (UploadFile, SendUploaded, DeleteUpload).

use std::collections::HashMap;
use std::time::Duration;

use super::fake::sender_description;
use super::*;
use crate::engine::files::transfers::SharedSent;
use crate::types::model::UploadState;

fn upload(t: &mut T, name: &str, path: PathBuf) -> Vec<Event> {
    let mut out = t.req(Request::UploadFile {
        name: name.into(),
        path,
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

/// The description text each connection was sent, parts joined.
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
        .filter_map(|e| {
            if let Event::Upload { state, .. } = e {
                Some(state.clone())
            } else {
                None
            }
        })
        .collect()
}

fn file_states(out: &[Event]) -> Vec<FileState> {
    messages(out)
        .iter()
        .map(|m| media(m).state.clone())
        .collect()
}

#[test]
fn a_file_put_up_once_reaches_five_friends_with_one_upload_and_one_fadd() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let friends: Vec<(i64, ConnId)> = ["bob", "carol", "dave", "erin", "fay"]
        .into_iter()
        .map(|n| t.friend(n))
        .collect();
    let path = put(&t, "a.bin");
    let ready = upload(&mut t, "att", path);
    assert!(matches!(
        upload_states(&ready)[..],
        [UploadState::Ready { .. }]
    ));
    let mut last = Vec::new();
    for (friend, _) in &friends {
        last = give(&mut t, *friend, "att");
    }
    assert_eq!(fake.with(|s| s.uploads.len()), 1, "the bytes went up once");
    assert_eq!(fake.with(|s| s.adds.clone()), [4], "one FADD for the fifth");
    let got = described(&t);
    let texts: Vec<Vec<String>> = friends.iter().map(|(_, c)| got[c].clone()).collect();
    let want: Vec<Vec<String>> = (1..=5).map(|n| vec![format!("{}#{n}", known())]).collect();
    assert_eq!(
        texts, want,
        "each friend gets a recipient description of their own"
    );
    assert_eq!(file_states(&last).last(), Some(&FileState::Sent));
}

#[test]
fn a_usable_upload_asked_for_again_is_kept_and_said_ready() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let path = put(&t, "a.bin");
    upload(&mut t, "att", path.clone());
    let again = upload(&mut t, "att", path);
    assert_eq!(fake.with(|s| s.uploads.len()), 1);
    let expires = Some(1_800_000_000);
    assert_eq!(upload_states(&again), [UploadState::Ready { expires }]);
}

#[test]
fn a_message_sent_before_the_upload_is_ready_waits_for_it() {
    let (mut t, fake) = setup();
    fake.with(|s| {
        s.description = known();
        s.hold = true;
    });
    let (bob, bob_conn) = t.friend("bob");
    let path = put(&t, "a.bin");
    upload(&mut t, "att", path);
    let out = give(&mut t, bob, "att");
    assert_eq!(file_states(&out), [FileState::Sending { percent: 0 }]);
    assert!(described(&t).is_empty(), "no description before the upload");
    let job = fake.with(|s| s.jobs[0]);
    let result = Ok(SharedSent {
        sender: sender_description(),
        descriptions: vec!["one".into(), "two".into()],
        expires: None,
    });
    let key = FileKey::shared(1);
    t.e.on_job(JobDone::File(FileDone::SharedUploaded { key, job, result }));
    let out = t.out();
    assert_eq!(described(&t)[&bob_conn], ["one"]);
    assert_eq!(file_states(&out), [FileState::Sent]);
}

#[test]
fn an_upload_about_to_expire_is_refused_then_made_again_and_the_old_one_deleted() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let (bob, _) = t.friend("bob");
    let path = put(&t, "a.bin");
    upload(&mut t, "att", path.clone());
    // The fake's files expire at 1 800 000 000 s; the clock starts at 1 795 000 000 s.
    t.clock.advance(Duration::from_secs(5_000_000 - 3_600));
    let out = give(&mut t, bob, "att");
    let failed = out.iter().any(|e| {
        matches!(e, Event::Failed { request: RequestKind::SendFile, detail, .. }
            if detail == "the upload expired")
    });
    assert!(failed, "{out:?}");
    assert!(matches!(
        upload_states(&out)[..],
        [UploadState::Failed { .. }]
    ));
    upload(&mut t, "att", path);
    assert_eq!(fake.with(|s| s.uploads.len()), 2, "made again");
    assert_eq!(
        fake.with(|s| s.deleted),
        0,
        "a failed upload has nothing to delete"
    );
}

#[test]
fn an_upload_made_again_for_another_file_deletes_the_first_from_the_servers() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let p = put(&t, "a.bin");
    upload(&mut t, "att", p);
    let p = put(&t, "b.bin");
    upload(&mut t, "att", p);
    assert_eq!(fake.with(|s| (s.uploads.len(), s.deleted)), (2, 1));
}

#[test]
fn the_servers_dropping_the_file_fails_the_waiting_message_and_the_upload() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let friends: Vec<i64> = ["bob", "carol", "dave", "erin", "fay"]
        .into_iter()
        .map(|n| t.friend(n).0)
        .collect();
    let p = put(&t, "a.bin");
    upload(&mut t, "att", p);
    for f in &friends[..4] {
        give(&mut t, *f, "att");
    }
    fake.with(|s| s.gone = true);
    let out = give(&mut t, friends[4], "att");
    assert_eq!(file_states(&out).last(), Some(&FileState::Failed));
    assert!(matches!(
        upload_states(&out)[..],
        [UploadState::Failed { .. }]
    ));
    let refused = t.req(Request::SendUploaded {
        chat: ChatRef::Direct(friends[0]),
        name: "att".into(),
        kind: FileKind::File,
        preview: None,
        duration: None,
        text: String::new(),
    });
    assert!(refused.iter().any(|e| matches!(e, Event::Failed { .. })));
}

#[test]
fn a_deleted_upload_leaves_the_servers_and_a_later_send_is_refused() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let (bob, _) = t.friend("bob");
    let p = put(&t, "a.bin");
    upload(&mut t, "att", p);
    let out = t.req(Request::DeleteUpload { name: "att".into() });
    assert_eq!(upload_states(&out), [UploadState::Deleted]);
    assert_eq!(fake.with(|s| s.deleted), 1);
    let out = give(&mut t, bob, "att");
    let refused = out
        .iter()
        .any(|e| matches!(e, Event::Failed { detail, .. } if detail == "no upload of that name"));
    assert!(refused, "{out:?}");
    assert!(messages(&out).is_empty(), "no message went");
}

#[test]
fn an_upload_cut_short_by_a_restart_fails_its_message_and_is_made_again() {
    let (mut t, fake) = setup();
    fake.with(|s| {
        s.description = known();
        s.hold = true;
    });
    let (bob, _) = t.friend("bob");
    let path = put(&t, "a.bin");
    upload(&mut t, "att", path.clone());
    let m = messages(&give(&mut t, bob, "att")).remove(0);
    let mut t = t.restarted();
    t.e.files.transfers = Box::new(fake.clone());
    let it = t.e.item(m.chat, m.id).unwrap().unwrap();
    assert!(matches!(
        it.body,
        MessageBody::File(Media {
            state: FileState::Failed,
            ..
        })
    ));
    let out = give(&mut t, bob, "att");
    let refused = out.iter().any(
        |e| matches!(e, Event::Failed { detail, .. } if detail.contains("cut short by a restart")),
    );
    assert!(refused, "{out:?}");
    upload(&mut t, "att", path);
    assert_eq!(fake.with(|s| s.uploads.len()), 2);
}

#[test]
fn an_upload_goes_to_friends_only_and_its_name_has_a_limit() {
    let (mut t, fake) = setup();
    fake.with(|s| s.description = known());
    let p = put(&t, "a.bin");
    upload(&mut t, "att", p);
    let out = t.req(Request::SendUploaded {
        chat: ChatRef::Group(1),
        name: "att".into(),
        kind: FileKind::File,
        preview: None,
        duration: None,
        text: String::new(),
    });
    assert!(out.iter().any(|e| matches!(e, Event::Failed { .. })));
    let out = t.req(Request::UploadFile {
        name: "n".repeat(129),
        path: put(&t, "b.bin"),
    });
    assert!(out.iter().any(|e| matches!(e, Event::Failed { .. })));
    assert_eq!(fake.with(|s| s.uploads.len()), 1);
}

#[test]
fn a_file_put_up_once_is_cut_as_its_request_asks_and_a_message_file_as_the_apps_cut_it() {
    use crate::types::model::ChunkPlan;
    let (mut t, fake) = setup();
    fake.with(|s| s.hold = true);
    let (bob, _) = t.friend("bob");
    let path = put(&t, "clip.mp4");
    t.req(Request::UploadPlanned {
        name: "clip".into(),
        path: path.clone(),
        plan: ChunkPlan::Streaming,
    });
    t.req(Request::UploadFile {
        name: "plain".into(),
        path: put(&t, "a.bin"),
    });
    t.req(Request::SendFile {
        chat: ChatRef::Direct(bob),
        path,
        kind: FileKind::File,
        preview: None,
        duration: None,
        text: String::new(),
    });
    let plans = fake.with(|s| s.plans.clone());
    assert_eq!(
        plans,
        [ChunkPlan::Streaming, ChunkPlan::Default, ChunkPlan::Default]
    );
}
