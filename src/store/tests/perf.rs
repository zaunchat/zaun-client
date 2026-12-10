//! What a browser save costs (`save` against `saveChanges`), over stores the size of a member's
//! and of a busy owner's. Ignored by default; run with
//! `cargo test --release --lib store::tests::perf -- --ignored --nocapture --test-threads 1`.
#![allow(clippy::disallowed_methods, reason = "a timing reads the real clock")]

use std::time::Instant;

use crate::store::Store;

/// `n` bytes that do not compress, as keys and ratchet states.
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// A store of `rows` rows of `size` bytes (as ratchets, queues and kept records are).
fn filled(rows: usize, size: usize) -> Store {
    let mut s = Store::open_memory("k").unwrap();
    for i in 0..rows {
        s.put("ns", format!("row{i}").as_bytes(), &noise(size, i as u64))
            .unwrap();
    }
    s
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "a timing: run it by hand"]
fn perf_a_whole_save_against_the_changes_of_one_turn() {
    println!("| store | save: ms / bytes | saveChanges after one turn: ms / bytes |");
    println!("|---|---|---|");
    for (rows, size) in [(80, 2_500), (800, 2_500), (4_000, 2_500)] {
        let mut s = filled(rows, size);
        // The first save: changes follow it.
        s.export_snapshot().unwrap();
        // One busy turn: a ratchet step, a queue record, two cursors.
        let turn = |s: &mut Store, k: usize| {
            for j in 0..4 {
                let row = (k * 4 + j) % rows;
                s.put(
                    "ns",
                    format!("row{row}").as_bytes(),
                    &noise(2_500, (k * 7 + j) as u64),
                )
                .unwrap();
            }
        };
        let (mut whole, mut whole_len) = (0.0, 0);
        let (mut delta, mut delta_len) = (0.0, 0);
        let rounds = 20;
        for k in 0..rounds {
            turn(&mut s, k);
            let t = Instant::now();
            let bytes = s.export_changes().unwrap();
            delta += ms(t);
            delta_len = bytes.len();
            turn(&mut s, k + 1);
            let t = Instant::now();
            let bytes = s.export_snapshot().unwrap();
            whole += ms(t);
            whole_len = bytes.len();
        }
        println!(
            "| {} KiB | {:.2} / {whole_len} | {:.3} / {delta_len} |",
            rows * size / 1024,
            whole / f64::from(rounds as u32),
            delta / f64::from(rounds as u32)
        );
    }
}
