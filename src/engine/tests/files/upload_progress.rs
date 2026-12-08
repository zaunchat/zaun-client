//! Files: a file put up once tells how far it got against its name, for the run still wanted only.

use super::*;

fn told(out: Vec<Event>) -> Vec<(String, u64, u64)> {
    (out.into_iter())
        .filter_map(|e| {
            if let Event::UploadProgress { name, sent, total } = e {
                Some((name, sent, total))
            } else {
                None
            }
        })
        .collect()
}

fn progress(t: &mut T, key: FileKey, job: u64, sent: u64) -> Vec<(String, u64, u64)> {
    let total = 100;
    t.e.on_job(JobDone::File(FileDone::UploadProgress {
        key,
        job,
        sent,
        total,
    }));
    told(t.out())
}

#[test]
fn a_file_put_up_once_tells_its_bytes_against_its_name_until_it_is_dropped() {
    let (mut t, fake) = setup();
    fake.with(|s| s.hold = true);
    let path = put(&t, "a.bin");
    t.req(Request::UploadFile {
        name: "att".into(),
        path,
    });
    let (key, job) = fake.with(|s| (s.uploads[0], s.jobs[0]));
    assert!(key.is_shared());
    assert_eq!(progress(&mut t, key, job, 0), [("att".into(), 0, 100)]);
    assert_eq!(progress(&mut t, key, job, 40), [("att".into(), 40, 100)]);
    assert!(progress(&mut t, key, job + 1, 50).is_empty(), "another run");
    t.req(Request::DeleteUpload { name: "att".into() });
    assert!(progress(&mut t, key, job, 60).is_empty(), "dropped");
}

#[test]
fn a_messages_file_still_tells_its_percent_on_the_message() {
    let (mut t, fake) = setup();
    fake.with(|s| s.hold = true);
    let (bob, _) = t.friend("bob");
    let path = put(&t, "a.bin");
    t.req(Request::SendFile {
        chat: ChatRef::Direct(bob),
        path,
        kind: FileKind::File,
        preview: None,
        duration: None,
        text: String::new(),
    });
    t.out();
    let (key, job) = fake.with(|s| (s.uploads[0], s.jobs[0]));
    assert!(!key.is_shared());
    t.e.on_job(JobDone::File(FileDone::Progress {
        key,
        job,
        percent: 25,
    }));
    let out = t.out();
    assert_eq!(
        media(&messages(&out)[0]).state,
        FileState::Sending { percent: 25 }
    );
    assert!(
        told(out).is_empty(),
        "no upload's progress for a message's file"
    );
}
