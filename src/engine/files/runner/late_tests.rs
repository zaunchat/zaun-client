//! A stream whose reader comes late, after the last chunk and so after the whole-file verdict: always so for a file of one chunk, whose first chunk is its last.
use super::stream_tests::{KEY, opened, until_done};
use crate::crypto::{random_vec, sha3_256};
use crate::engine::files::transfers::FileDone;
use crate::xftp::Checked;

const KB: u32 = 1024;

/// Uploads `len` random bytes in chunks of `sizes`, lets every chunk and the verdict through
/// before anyone takes the stream, then reads it as `openAttachment`'s reader would.
fn read_late(len: usize, sizes: &[u32]) {
    let content = random_vec(len).unwrap();
    let (mut rig, fd) = opened(&content);
    let layout: Vec<u32> = fd.chunks.iter().map(|c| c.chunk_size).collect();
    assert_eq!(layout, sizes, "{len} bytes");
    let FileDone::Downloaded { result: Ok(_), .. } = until_done(&mut rig) else {
        panic!("{len} bytes: the verdict is the download's result")
    };
    for _ in 0..20 {
        assert!(rig.turn(&mut Vec::new()).is_none(), "{len} bytes: ended");
    }
    let s = (rig.runner.stream(KEY)).unwrap_or_else(|| panic!("{len} bytes: gone"));
    let (size, hash) = (len as u64, sha3_256(&content));
    s.expect(size, hash);
    assert!(s.failure().is_none(), "{len} bytes: {:?}", s.failure());
    assert_eq!(s.size(), Some(size), "{len} bytes");
    let mid = len / 3;
    let end = len.min(mid + 4096);
    let got = s.read(mid as u64, 4096).unwrap().unwrap();
    assert_eq!(got, content[mid..end], "{len} bytes at {mid}");
    // The last chunk is padded past the content: a read there stops at the content's end.
    let tail = len.saturating_sub(100);
    let got = s.read(tail as u64, 4096).unwrap().unwrap();
    assert_eq!(got, content[tail..], "{len} bytes: the tail");
    assert!(s.read(size, 10).unwrap().unwrap().is_empty());
    let checked = Checked {
        size,
        sha3_256: hash,
    };
    assert_eq!(s.verdict(), Some(Ok(checked)), "{len} bytes");
    // The reader lets go: nothing is left to read it, and the stream ends.
    drop(s);
    let FileDone::Downloaded { result: Err(e), .. } = until_done(&mut rig) else {
        panic!("{len} bytes: the stream's end")
    };
    assert!(e.contains("cancelled"), "{e}");
    assert!(rig.runner.stream(KEY).is_none());
}

#[test]
fn a_one_chunk_stream_waits_for_the_reader_that_comes_after_its_verdict() {
    read_late(30_000, &[64 * KB]);
    read_late(200_000, &[256 * KB]);
    read_late(900_000, &[1024 * KB]);
    read_late(4_082_990, &[4096 * KB]);
}

#[test]
fn a_stream_waits_for_a_reader_that_comes_after_its_every_chunk() {
    read_late(300_000, &[256 * KB, 64 * KB]);
    read_late(2_000_000, &[1024 * KB, 1024 * KB]);
}

#[test]
fn an_empty_file_streams_as_one_chunk_of_padding() {
    read_late(0, &[64 * KB]);
}

#[test]
fn a_reader_that_holds_its_stream_from_the_start_reads_every_chunk() {
    let content = random_vec(2_000_000).unwrap();
    let (mut rig, fd) = opened(&content);
    assert_eq!(fd.chunks.len(), 2);
    let s = rig.runner.stream(KEY).unwrap();
    s.expect(2_000_000, sha3_256(&content));
    while s.verdict().is_none() {
        rig.turn(&mut Vec::new());
    }
    assert!(matches!(s.verdict(), Some(Ok(_))));
    let got = s.read(1_500_000, 1000).unwrap().unwrap();
    assert_eq!(got, content[1_500_000..1_501_000]);
    assert!(rig.runner.stream(KEY).is_some(), "held, so open");
}
