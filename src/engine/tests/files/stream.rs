//! Files: read while they download.

use super::*;

fn offer_video(t: &mut T) -> (i64, ChatMessage, ConnId) {
    let (bob, conn) = t.friend("bob");
    let m = peer_offers(
        t,
        &conn,
        offered(
            MsgContent::File {
                text: String::new(),
            },
            "clip.mp4",
            40 * 1024 * KB,
        ),
    );
    (bob, m, conn)
}

#[test]
fn a_streamed_file_opens_its_stream_once_the_description_is_whole_and_fetches_nothing_whole() {
    let (mut t, fake) = setup();
    let (bob, m, conn) = offer_video(&mut t);
    let out = t.req(Request::StreamFile {
        chat: m.chat,
        item: m.id,
    });
    assert_eq!(
        media(&messages(&out)[0]).state,
        FileState::Receiving { percent: 0 }
    );
    assert!(fake.with(|s| s.streams.is_empty()), "no description yet");
    let shared = shared_of(&mut t, bob, m.id);
    for (n, p) in parts(&shared, &known(), 300).into_iter().enumerate() {
        t.peer_says(&conn, 10 + n as i64, p);
    }
    let key = FileKey::of(m.chat, m.id);
    assert_eq!(fake.with(|s| s.streams.clone()), [key]);
    assert!(fake.with(|s| s.downloads.is_empty()), "never fetched whole");

    // The whole-file checks passed: the stream's result is the download's.
    let done = FileDone::Downloaded {
        key,
        job: fake.with(|s| s.jobs[0]),
        result: Ok(PathBuf::from("/stream/1/2")),
    };
    t.e.on_job(JobDone::File(done));
    let shown = messages(&t.out());
    assert!(matches!(media(&shown[0]).state, FileState::Received(_)));
    assert!(t.e.files.streamed.is_empty(), "forgotten once over");
}

#[test]
fn a_file_received_after_a_stream_failed_is_fetched_whole() {
    let (mut t, fake) = setup();
    fake.with(|s| {
        s.save_as = "clip.mp4".into();
        s.hold = true;
    });
    let (bob, m, conn) = offer_video(&mut t);
    t.req(Request::StreamFile {
        chat: m.chat,
        item: m.id,
    });
    let shared = shared_of(&mut t, bob, m.id);
    for (n, p) in parts(&shared, &known(), 300).into_iter().enumerate() {
        t.peer_says(&conn, 10 + n as i64, p);
    }
    let key = FileKey::of(m.chat, m.id);
    let done = FileDone::Downloaded {
        key,
        job: fake.with(|s| s.jobs[0]),
        result: Err("transfer cancelled".into()),
    };
    t.e.on_job(JobDone::File(done));
    assert_eq!(media(&messages(&t.out())[0]).state, FileState::Failed);
    t.req(Request::ReceiveFile {
        chat: m.chat,
        item: m.id,
    });
    assert_eq!(fake.with(|s| s.downloads.clone()), [key]);
    assert_eq!(fake.with(|s| s.streams.len()), 1);
}
