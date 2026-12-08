//! A video cut for streaming: its ramped chunks make a valid description, it reads back whole, and a reader needs only its small first chunk to start and its small last one for the tail.
use super::fake_server::Fake;
use super::stream::{fgets, read, step, upload_as};
use crate::crypto::{random_vec, sha3_256};
use crate::types::model::ChunkPlan;
use crate::xftp::description::{FileChunk, FileDescription, encode_description};
use crate::xftp::{CHUNK_SIZE_0 as K64, CHUNK_SIZE_1 as K256, CHUNK_SIZE_2 as M1};
use crate::xftp::{CHUNK_SIZE_3 as M4, MemStream, plan_chunk_sizes};

const LIMIT: u64 = 64 << 20;
const LEN: usize = 3_500_000;

fn sizes(fd: &FileDescription) -> Vec<u32> {
    fd.chunks.iter().map(|c| c.chunk_size).collect()
}

#[test]
fn a_streamed_videos_description_names_its_mixed_chunks_and_validates() {
    let fake = Fake::new();
    let fd = upload_as(&fake, &random_vec(LEN).unwrap(), ChunkPlan::Streaming);
    assert_eq!(sizes(&fd), [K256, M1, M1, M1, K64, K64]);
    fd.validate().unwrap();
    let again = FileDescription::parse_valid(&encode_description(&fd)).unwrap();
    assert_eq!(sizes(&again), sizes(&fd), "each size survives the text");
    let old = upload_as(&fake, &random_vec(LEN).unwrap(), ChunkPlan::Default);
    assert_eq!(sizes(&old), [M4], "the apps' plan: one chunk");
    assert!(fd.size < old.size, "rounded to 64 KiB, not to a chunk");
}

#[test]
fn a_streamed_video_reads_back_whole_and_passes_the_whole_file_checks() {
    let fake = Fake::new();
    let content = random_vec(LEN).unwrap();
    let fd = upload_as(&fake, &content, ChunkPlan::Streaming);
    let mut m = MemStream::new(&fd, LIMIT, 16 << 20, 8 << 20).unwrap();
    let mut rig = None;
    let got = read(&fake, &mut rig, &mut m, 0, LEN as u64);
    assert_eq!(got, content);
    while step(&fake, &mut rig, &mut m).unwrap() {}
    let checked = m.verdict().unwrap().as_ref().unwrap();
    assert_eq!(
        (checked.size, checked.sha3_256),
        (LEN as u64, sha3_256(&content))
    );
}

#[test]
fn a_streamed_video_plays_from_its_first_256_kib_and_reads_ahead_in_1_mib_chunks() {
    let fake = Fake::new();
    let content = random_vec(LEN).unwrap();
    let fd = upload_as(&fake, &content, ChunkPlan::Streaming);
    let before = fgets(&fake);
    let mut m = MemStream::new(&fd, LIMIT, 16 << 20, 8 << 20).unwrap();
    let mut rig = None;
    assert_eq!(read(&fake, &mut rig, &mut m, 0, 4096), content[..4096]);
    assert_eq!(
        fgets(&fake) - before,
        1,
        "the first byte needs the 256 KiB chunk only"
    );
    assert!(
        step(&fake, &mut rig, &mut m).unwrap(),
        "the next chunk, unasked"
    );
    let next = 300_000;
    assert!(
        m.read(next, 10).unwrap().is_some(),
        "fetched before it was asked for"
    );
}

/// An MP4 with its index at the end: the player reads the front, then the tail.
#[test]
fn a_streamed_videos_tail_needs_only_its_first_and_last_small_chunks() {
    let fake = Fake::new();
    let content = random_vec(LEN).unwrap();
    let fd = upload_as(&fake, &content, ChunkPlan::Streaming);
    let before = fgets(&fake);
    let mut m = MemStream::new(&fd, LIMIT, 16 << 20, 0).unwrap();
    let mut rig = None;
    let at = LEN as u64 - 1_000;
    assert_eq!(
        read(&fake, &mut rig, &mut m, at, 1_000),
        content[LEN - 1_000..]
    );
    assert_eq!(fgets(&fake) - before, 2, "chunk 0, then the last (64 KiB)");
}

/// The description of `size` bytes cut by `plan`, its chunks like `like`'s second.
fn described(like: &FileDescription, size: u64, plan: ChunkPlan) -> String {
    let sizes = plan_chunk_sizes(size, plan);
    let mut fd = like.clone();
    fd.chunk_size = sizes[0];
    fd.size = sizes.iter().map(|s| u64::from(*s)).sum();
    fd.chunks = (sizes.iter().zip(1u32..))
        .map(|(s, n)| FileChunk {
            chunk_no: n,
            chunk_size: *s,
            ..like.chunks[1].clone()
        })
        .collect();
    fd.validate().unwrap();
    encode_description(&fd)
}

/// zaun-client hands a relay upload's sender description to the host within 49 152 bytes
/// (`ATTACHMENT_DESCRIPTION_MAX`), which the apps' plan meets for 1 GiB with about 39 KB.
#[test]
fn a_streamed_gigabytes_description_stays_within_a_tenth_of_the_apps() {
    let fake = Fake::new();
    let like = upload_as(&fake, &random_vec(LEN).unwrap(), ChunkPlan::Streaming);
    let size = (1 << 30) + 64;
    let apps = described(&like, size, ChunkPlan::Default).len();
    let streamed = described(&like, size, ChunkPlan::Streaming).len();
    assert!(streamed * 10 <= apps * 11, "{streamed} against {apps}");
    assert!(streamed < 49_152, "{streamed}");
}
