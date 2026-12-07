//! Streams in the runner against the in-process XFTP server: the tail read first, the verdict told while the stream stays open, a close, a stream its reader let go.
use std::path::PathBuf;
use std::sync::Arc;

use super::tests::Rig;
use crate::crypto::sha3_256;
use crate::engine::files::transfers::{DownloadReq, FileDone, FileKey, Transfers};
use crate::xftp::description::FileDescription;
use crate::xftp::tests::fake_server::Fake;

pub(super) const KEY: FileKey = FileKey { friend: 2, item: 9 };

/// A rig with `content` uploaded and a stream of it opened, and the file's description.
pub(super) fn opened(content: &[u8]) -> (Rig, FileDescription) {
    let fake = Arc::new(Fake::new());
    let mut rig = Rig::new(&fake, 8 << 20);
    let (done, _) = rig.upload(&fake, content, Arc::default());
    let FileDone::Uploaded {
        result: Ok(sent), ..
    } = done
    else {
        panic!("{done:?}")
    };
    let fd = FileDescription::parse_valid(&sent.description).unwrap();
    let req = DownloadReq {
        key: KEY,
        job: 3,
        description: fd.clone(),
        work_dir: PathBuf::new(),
        dest_dir: PathBuf::new(),
        max_size: u64::MAX,
        cancel: Arc::default(),
    };
    rig.transfers.stream(req, rig.tx.clone());
    rig.runner.tick(0);
    (rig, fd)
}

/// Moves bytes until a job reports its end.
pub(super) fn until_done(rig: &mut Rig) -> FileDone {
    for _ in 0..5_000 {
        if let Some(done) = rig.turn(&mut Vec::new()) {
            return done;
        }
    }
    panic!("no result");
}

#[test]
fn a_stream_reads_its_tail_first_and_tells_its_verdict_while_it_stays_open() {
    let content = crate::crypto::random_vec(1_500_000).unwrap();
    let (mut rig, _) = opened(&content);
    let s = rig.runner.stream(KEY).unwrap();
    s.expect(1_500_000, sha3_256(&content));
    let mut told = None;
    let tail = loop {
        if let Some(b) = s.read(1_499_000, 1000).unwrap() {
            break b;
        }
        told = told.or(rig.turn(&mut Vec::new()));
    };
    assert_eq!(tail, content[1_499_000..]);
    assert_eq!(s.size(), Some(1_500_000));
    let FileDone::Downloaded {
        result: Ok(path), ..
    } = told.unwrap_or_else(|| until_done(&mut rig))
    else {
        panic!("the verdict is the download's result")
    };
    assert_eq!(path, PathBuf::from("/stream/2/9"));
    let checked = s.verdict().unwrap().unwrap();
    assert_eq!(checked.sha3_256, sha3_256(&content));
    assert!(rig.runner.stream(KEY).is_some(), "still open for reads");
    assert_eq!(s.read(0, 10).unwrap().unwrap(), content[..10]);
    s.close();
    let FileDone::Downloaded { result: Err(e), .. } = until_done(&mut rig) else {
        panic!()
    };
    assert!(e.contains("cancelled"), "{e}");
    assert!(rig.runner.stream(KEY).is_none(), "gone once closed");
    assert!(s.read(0, 10).is_err(), "no read after a close");
    assert!(s.failure().is_some());
}

#[test]
fn a_stream_its_reader_let_go_ends_once_its_checks_are_done() {
    let content = crate::crypto::random_vec(300_000).unwrap();
    let (mut rig, _) = opened(&content);
    drop(rig.runner.stream(KEY).unwrap());
    assert!(matches!(
        until_done(&mut rig),
        FileDone::Downloaded { result: Ok(_), .. }
    ));
    assert!(matches!(
        until_done(&mut rig),
        FileDone::Downloaded { result: Err(_), .. }
    ));
    assert!(rig.runner.stream(KEY).is_none());
}

#[test]
fn a_released_read_fetches_nothing_more_for_it() {
    let content = crate::crypto::random_vec(1_500_000).unwrap();
    let (mut rig, _) = opened(&content);
    let s = rig.runner.stream(KEY).unwrap();
    while s.read(0, 1).unwrap().is_none() {
        rig.turn(&mut Vec::new());
    }
    assert!(s.read(1_499_000, 1000).unwrap().is_none());
    s.release(1_499_000);
    s.refuse("the attachment's size");
    let f = s.failure().unwrap();
    assert!(f.integrity, "a refusal reads as a failed check");
    assert!(s.read(0, 1).is_err());
}
