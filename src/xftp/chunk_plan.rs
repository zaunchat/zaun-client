//! Chunk sizes by plan: the SimpleX apps' (Client.hs `prepareChunkSizes`), or a streamed file's, small first and small last, in no more bytes than theirs.
use crate::types::model::ChunkPlan;

use super::chunks::{
    CHUNK_SIZE_0, CHUNK_SIZE_1, CHUNK_SIZE_2, CHUNK_SIZE_3, MB, prepare_chunk_sizes,
};

/// A streamed file has 1 MiB chunks up to this far in, then 4 MiB ones.
const RAMP_END: u64 = 8 * MB;

/// The chunk sizes for an encrypted payload of `size` bytes under `plan`.
#[must_use]
pub fn plan_chunk_sizes(size: u64, plan: ChunkPlan) -> Vec<u32> {
    match plan {
        ChunkPlan::Default => prepare_chunk_sizes(size),
        ChunkPlan::Streaming => streaming_chunk_sizes(size),
    }
}

/// 256 KiB first, so a reader has the front (the header, the content's start) early; 1 MiB
/// chunks to `RAMP_END`, then 4 MiB ones while more than 4 MiB is left; then 1 MiB ones, and a
/// tail of at most 1 MiB in the fewest chunks that hold it exactly. Every server size is a
/// multiple of 64 KiB, so the total is the payload rounded up to 64 KiB: the least any plan
/// can take, never more than `prepare_chunk_sizes`'s.
fn streaming_chunk_sizes(size: u64) -> Vec<u32> {
    let step = u64::from(CHUNK_SIZE_0);
    let total = size.div_ceil(step) * step;
    let mut left = total;
    let mut sizes = Vec::new();
    let take = |sizes: &mut Vec<u32>, left: &mut u64, chunk: u32| {
        sizes.push(chunk);
        *left -= u64::from(chunk);
    };
    if left > u64::from(CHUNK_SIZE_1) {
        take(&mut sizes, &mut left, CHUNK_SIZE_1);
    }
    while total - left < RAMP_END && left > MB {
        take(&mut sizes, &mut left, CHUNK_SIZE_2);
    }
    while left > u64::from(CHUNK_SIZE_3) {
        take(&mut sizes, &mut left, CHUNK_SIZE_3);
    }
    for chunk in [CHUNK_SIZE_2, CHUNK_SIZE_1, CHUNK_SIZE_0] {
        while left >= u64::from(chunk) {
            take(&mut sizes, &mut left, chunk);
        }
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xftp::chunks::{GB, KB, SERVER_CHUNK_SIZES};

    const K64: u32 = CHUNK_SIZE_0;
    const K256: u32 = CHUNK_SIZE_1;
    const M1: u32 = CHUNK_SIZE_2;
    const M4: u32 = CHUNK_SIZE_3;

    fn sum(sizes: &[u32]) -> u64 {
        sizes.iter().map(|s| u64::from(*s)).sum()
    }

    fn streaming(size: u64) -> Vec<u32> {
        plan_chunk_sizes(size, ChunkPlan::Streaming)
    }

    #[test]
    fn the_default_plan_is_the_apps_own() {
        for size in [1, 200 * KB, 3_500_000, 100_000_000] {
            assert_eq!(
                plan_chunk_sizes(size, ChunkPlan::Default),
                prepare_chunk_sizes(size)
            );
        }
    }

    #[test]
    fn a_streamed_file_starts_small_ramps_up_and_ends_small() {
        // Encrypted payloads: the file, its header and 24 bytes of length and tag.
        assert_eq!(streaming(200_040), [K256]);
        assert_eq!(streaming(1_000_040), [K256, K256, K256, K256]);
        assert_eq!(streaming(3_500_040), [K256, M1, M1, M1, K64, K64]);
        let ten = streaming(10_000_040);
        assert_eq!(ten[..10], [K256, M1, M1, M1, M1, M1, M1, M1, M1, M1]);
        assert_eq!(ten[10..], [K256, K64]);
        let hundred = streaming(100_000_040);
        assert_eq!(hundred[..9], [K256, M1, M1, M1, M1, M1, M1, M1, M1]);
        let tail = hundred.len() - 5;
        assert!(hundred[9..tail].iter().all(|s| *s == M4));
        assert_eq!(hundred[tail..], [M1, M1, M1, K64, K64]);
    }

    #[test]
    fn a_streamed_file_takes_the_payload_rounded_to_64_kib_and_never_more_than_the_default() {
        let edges = [K64, K256, M1, M4].map(u64::from);
        let mut sizes = vec![1, 2 * GB, 5 * GB, 1_000_000_007];
        for e in edges {
            for n in [1, 2, 3, 4, 5, 7, 9, 31] {
                for d in [-1i64, 0, 1] {
                    sizes.push((e * n * 3 / 4).saturating_add_signed(d).max(1));
                    sizes.push((e * n).saturating_add_signed(d).max(1));
                }
            }
        }
        for size in sizes {
            let s = streaming(size);
            assert_eq!(sum(&s), size.div_ceil(64 * KB) * 64 * KB, "{size}");
            assert!(sum(&s) <= sum(&prepare_chunk_sizes(size)), "{size}");
            assert!(s.iter().all(|c| SERVER_CHUNK_SIZES.contains(c)), "{size}");
            assert!(s[0] <= K256, "{size}: a small first chunk");
            assert!(*s.last().unwrap() <= M1, "{size}: a small last chunk");
        }
    }
}
