//! Reading a file at any offset while it downloads from the in-process server: chunks checked before use, the tail first, a small cache, the whole-file verdict.
use super::fake_server::Fake;
use super::rig::{Rig, T0};
use crate::crypto::{random_vec, sha3_256};
use crate::types::model::ChunkPlan;
use crate::xftp::description::FileDescription;
use crate::xftp::{MemStream, MemUpload, SessionEvent, Step, XftpError};

const LIMIT: u64 = 64 << 20;

fn upload(fake: &Fake, content: &[u8]) -> FileDescription {
    upload_as(fake, content, ChunkPlan::Default)
}

/// Puts `content` up cut by `plan`; the recipient's description.
pub(super) fn upload_as(fake: &Fake, content: &[u8], plan: ChunkPlan) -> FileDescription {
    let servers = [fake.address.clone()];
    let mut up = MemUpload::planned(content, "clip.mp4", &servers, 1, None, plan).unwrap();
    let mut rig: Option<Rig> = None;
    loop {
        let call = match up.next_step().unwrap() {
            Step::Done(u) => return u.recipients[0].clone(),
            Step::Call(c) => c,
        };
        let r = rig.get_or_insert_with(|| ready(fake));
        r.s.send(
            call.key.as_ref(),
            &call.entity,
            &call.cmd,
            &call.file,
            call.max_file,
            T0,
        )
        .unwrap();
        up.on_answer(answer(r)).unwrap();
    }
}

fn ready(fake: &Fake) -> Rig {
    let mut r = Rig::start(fake, 1 << 20);
    assert!(matches!(r.next(T0), SessionEvent::Ready));
    r
}

fn answer(r: &mut Rig) -> crate::xftp::Answer {
    match r.next(T0) {
        SessionEvent::Answer(a) => a,
        other => panic!("{other:?}"),
    }
}

/// Runs the stream's next FGET; `false` when it has none.
pub(super) fn step(
    fake: &Fake,
    rig: &mut Option<Rig>,
    m: &mut MemStream,
) -> Result<bool, XftpError> {
    let Some((chunk, call)) = m.next_call()? else {
        return Ok(false);
    };
    let r = rig.get_or_insert_with(|| ready(fake));
    r.s.send(
        call.key.as_ref(),
        &call.entity,
        &call.cmd,
        &call.file,
        call.max_file,
        T0,
    )?;
    m.on_answer(chunk, answer(r))?;
    Ok(true)
}

/// Fetches until `len` bytes from `offset` are read (as several reads when they span chunks).
pub(super) fn read(
    fake: &Fake,
    rig: &mut Option<Rig>,
    m: &mut MemStream,
    offset: u64,
    len: u64,
) -> Vec<u8> {
    let mut out = Vec::new();
    while (out.len() as u64) < len {
        let at = offset + out.len() as u64;
        match m.read(at, len - out.len() as u64).unwrap() {
            Some(b) if b.is_empty() => break,
            Some(b) => out.extend(b),
            None => assert!(
                step(fake, rig, m).unwrap(),
                "a read waits, so a chunk is due"
            ),
        }
    }
    out
}

pub(super) fn fgets(fake: &Fake) -> usize {
    let seen = fake.store.lock().unwrap().seen.clone();
    seen.iter().filter(|c| *c == "FGET").count()
}

#[test]
fn reads_at_any_offset_match_the_content_across_blocks_and_chunks() {
    let fake = Fake::new();
    let content = random_vec(700_000).unwrap();
    let fd = upload(&fake, &content);
    assert!(fd.chunks.len() > 2);
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    let mut rig = None;
    let boundary = u64::from(fd.chunks[0].chunk_size);
    let offsets = [
        0,
        1,
        63,
        64,
        65,
        4095,
        boundary - 300,
        boundary - 1,
        boundary,
        boundary + 7,
    ];
    for at in offsets.into_iter().chain([699_000, 699_999]) {
        let len = 1000.min(700_000 - at);
        let got = read(&fake, &mut rig, &mut m, at, len);
        assert_eq!(got, content[at as usize..(at + len) as usize], "at {at}");
    }
    assert_eq!(m.size(), Some(700_000));
    assert_eq!(m.file_name(), Some("clip.mp4"));
    assert!(m.read(700_000, 10).unwrap().unwrap().is_empty(), "the end");
}

/// An MP4 with its index at the end: the player reads the front, then the tail.
#[test]
fn the_tail_is_read_with_only_the_first_and_last_chunks_fetched() {
    let fake = Fake::new();
    let content = random_vec(1_500_000).unwrap();
    let fd = upload(&fake, &content);
    let before = fgets(&fake);
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    let mut rig = None;
    let tail = read(&fake, &mut rig, &mut m, 1_499_000, 1000);
    assert_eq!(tail, content[1_499_000..]);
    assert_eq!(
        fgets(&fake) - before,
        2,
        "chunk 0 for the header, then the last"
    );
}

#[test]
fn the_verdict_comes_once_every_chunk_went_through_the_checks_in_order() {
    let fake = Fake::new();
    let content = random_vec(700_000).unwrap();
    let fd = upload(&fake, &content);
    // A cache of one chunk: reads go backwards, so the checks fetch chunks again.
    let mut m = MemStream::new(&fd, LIMIT, 256 * 1024, 0).unwrap();
    let mut rig = None;
    for at in [650_000u64, 400_000, 200_000, 0] {
        let got = read(&fake, &mut rig, &mut m, at, 50_000);
        assert_eq!(got, content[at as usize..at as usize + 50_000]);
        assert!(
            m.verdict().is_none(),
            "not before the last chunk went through"
        );
    }
    while step(&fake, &mut rig, &mut m).unwrap() {}
    let checked = m.verdict().unwrap().as_ref().unwrap();
    assert_eq!(checked.size, 700_000);
    assert_eq!(checked.sha3_256, sha3_256(&content));
    assert!(m.next_call().unwrap().is_none(), "nothing more to fetch");
}

#[test]
fn reads_succeed_but_the_verdict_fails_when_the_file_digest_is_wrong() {
    let fake = Fake::new();
    let content = random_vec(300_000).unwrap();
    let mut fd = upload(&fake, &content);
    fd.digest[0] ^= 1;
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    let mut rig = None;
    assert_eq!(read(&fake, &mut rig, &mut m, 0, 10), content[..10]);
    let ended = loop {
        match step(&fake, &mut rig, &mut m) {
            Ok(true) => {}
            Ok(false) => panic!("the checks must end"),
            Err(e) => break e,
        }
    };
    assert!(
        matches!(ended, XftpError::Mismatch("file digest")),
        "{ended:?}"
    );
    let failure = m.verdict().unwrap().clone().unwrap_err();
    assert!(failure.integrity);
    assert_eq!(m.read(0, 10).unwrap_err(), failure, "no read after");
}

#[test]
fn a_chunk_that_fails_its_digest_is_never_read() {
    let fake = Fake::new();
    let content = random_vec(700_000).unwrap();
    let mut fd = upload(&fake, &content);
    let last = fd.chunks.len() - 1;
    fd.chunks[last].digest[0] ^= 1;
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    let mut rig = None;
    let ended = loop {
        assert!(
            m.read(699_000, 1000).unwrap().is_none(),
            "never the bad chunk's bytes"
        );
        if let Err(e) = step(&fake, &mut rig, &mut m) {
            break e;
        }
    };
    assert!(
        matches!(ended, XftpError::Mismatch("chunk digest")),
        "{ended:?}"
    );
}

#[test]
fn reading_ahead_fetches_the_chunks_after_the_last_read_within_its_budget() {
    let fake = Fake::new();
    let content = random_vec(700_000).unwrap();
    let fd = upload(&fake, &content);
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 300_000).unwrap();
    let mut rig = None;
    read(&fake, &mut rig, &mut m, 0, 10);
    let before = fgets(&fake);
    // The next chunk (256 KiB) fits the budget; the one after does not.
    assert!(step(&fake, &mut rig, &mut m).unwrap());
    assert_eq!(fgets(&fake) - before, 1);
    assert!(
        m.read(300_000, 10).unwrap().is_some(),
        "fetched before it was asked for"
    );
}

#[test]
fn a_description_over_the_limit_is_refused_before_any_fetch() {
    let fake = Fake::new();
    let fd = upload(&fake, &[7; 100_000]);
    let before = fgets(&fake);
    assert!(matches!(
        MemStream::new(&fd, 65_536, 1 << 20, 0),
        Err(XftpError::File(_))
    ));
    assert_eq!(fgets(&fake), before);
}

#[test]
fn a_broken_promise_fails_every_read_once_the_last_chunk_went_through() {
    let fake = Fake::new();
    let content = random_vec(700_000).unwrap();
    let fd = upload(&fake, &content);
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    let mut wrong = sha3_256(&content);
    wrong[0] ^= 1;
    m.expect(700_000, wrong);
    let mut rig = None;
    assert_eq!(
        read(&fake, &mut rig, &mut m, 0, 10),
        content[..10],
        "not known yet"
    );
    let ended = loop {
        match step(&fake, &mut rig, &mut m) {
            Ok(true) => {}
            Ok(false) => panic!("the checks must end"),
            Err(e) => break e,
        }
    };
    assert!(matches!(ended, XftpError::Mismatch(_)), "{ended:?}");
    let f = m.read(0, 10).unwrap_err();
    assert!(
        f.integrity,
        "nobody asked for the verdict, and still no read"
    );
}

#[test]
fn a_promised_length_is_checked_as_soon_as_chunk_0_tells_it() {
    let fake = Fake::new();
    let content = random_vec(300_000).unwrap();
    let fd = upload(&fake, &content);
    let mut m = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    m.expect(300_001, sha3_256(&content));
    let mut rig = None;
    assert!(m.read(0, 10).unwrap().is_none());
    assert!(
        step(&fake, &mut rig, &mut m).is_err(),
        "chunk 0 breaks the promise"
    );
    assert!(m.read(0, 10).unwrap_err().integrity);
    // Promised late, after the verdict passed: it is judged at once.
    let mut late = MemStream::new(&fd, LIMIT, 8 << 20, 0).unwrap();
    while step(&fake, &mut rig, &mut late).unwrap() {}
    assert!(late.verdict().unwrap().is_ok());
    let mut wrong = sha3_256(&content);
    wrong[1] ^= 1;
    late.expect(300_000, wrong);
    assert!(late.verdict().unwrap().as_ref().unwrap_err().integrity);
    assert!(late.read(0, 1).is_err());
}
