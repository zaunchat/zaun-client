//! A file put up once tells its bytes through the runner: nothing yet, then parts of chunks as they leave, then its end once, before its result.
use std::sync::Arc;

use super::tests::Rig;
use crate::crypto::random_vec;
use crate::engine::files::transfers::{FileDone, FileKey};
use crate::xftp::tests::fake_server::Fake;

/// What uploading `len` bytes as a file put up once told, checked against the rules.
fn told(len: usize) -> Vec<(u64, u64)> {
    let fake = Arc::new(Fake::new());
    let mut rig = Rig::new(&fake, 64 << 20);
    rig.key = FileKey::shared(5);
    let (done, _) = rig.upload(&fake, &random_vec(len).unwrap(), Arc::default());
    let FileDone::SharedUploaded { result: Ok(_), .. } = done else {
        panic!("{len} bytes: {done:?}");
    };
    let told = rig.told.clone();
    let total = told[0].1;
    assert_eq!(
        told[0],
        (0, total),
        "{len} bytes: the start, before any byte"
    );
    assert_eq!(told.last(), Some(&(total, total)), "{len} bytes: the end");
    assert!(told.iter().all(|t| t.1 == total));
    let ends = told.iter().filter(|t| t.0 == total).count();
    assert_eq!(ends, 1, "{len} bytes: the end once");
    assert!(
        told.windows(2).all(|w| w[1].0 > w[0].0),
        "{len} bytes: always further: {told:?}"
    );
    told
}

#[test]
fn a_file_of_one_small_chunk_tells_its_start_and_its_end() {
    let seen = told(200_000);
    assert_eq!(seen[0].1, 256 << 10, "one chunk of 256 KiB");
    assert!(seen.len() >= 2, "{seen:?}");
}

#[test]
fn a_file_of_several_chunks_tells_parts_of_chunks_before_each_is_up() {
    let seen = told(3_000_000);
    let total = seen[0].1;
    assert_eq!(total, 3 << 20, "three chunks of 1 MiB");
    let chunk = 1u64 << 20;
    let inside = seen.iter().filter(|t| t.0 % chunk != 0).count();
    assert!(inside > 0, "progress inside a chunk: {seen:?}");
    assert!(seen.len() > 4, "more than one step a chunk: {seen:?}");
}
