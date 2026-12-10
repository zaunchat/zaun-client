//! The packing rules: plain runs, compressed runs, and what does not compress.

use serde_json::Value;

use super::*;

fn plain(n: usize) -> Packed {
    Packed::Plain(vec![b'x'; n])
}

/// `n` bytes that do not compress, different for each `seed`.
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

/// A JSON string element of about `n` bytes: `"<word> <word> …"`, as chat text compresses.
fn words(n: usize, seed: u64) -> Vec<u8> {
    let vocab = [
        "post", "channel", "reply", "message", "member", "hello", "zaun", "ok",
    ];
    let mut out = String::from("\"");
    let mut i = seed as usize;
    while out.len() < n.saturating_sub(1) {
        out.push_str(vocab[i % vocab.len()]);
        out.push(' ');
        i = i.wrapping_mul(31).wrapping_add(7);
    }
    out.push('"');
    out.into_bytes()
}

/// The elements `out` carries, in order, as JSON values.
fn elements(out: &[Vec<u8>]) -> Vec<Value> {
    let mut all = Vec::new();
    for body in out {
        assert!(body.len() <= MAX_ENCODED_MSG_LENGTH_PQ);
        let plain = match body.split_first() {
            Some((b'X', rest)) => {
                let mut parts = crate::chat::compress::decompress_container(rest).unwrap();
                assert_eq!(parts.len(), 1);
                parts.remove(0)
            }
            _ => body.clone(),
        };
        match serde_json::from_slice::<Value>(&plain).unwrap() {
            Value::Array(items) if plain[0] == b'[' => all.extend(items),
            one => all.push(one),
        }
    }
    all
}

#[test]
fn small_items_share_a_message_and_large_ones_do_not() {
    let out = pack(vec![plain(10), plain(20), plain(30)]).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].len(), 2 + 10 + 20 + 30 + 2);
    assert_eq!(out[0][0], b'[');

    let big = MAX_ENCODED_MSG_LENGTH_PQ - 10;
    let out = pack(vec![
        Packed::Plain(noise(big, 1)),
        Packed::Plain(noise(20, 2)),
        Packed::Plain(noise(30, 3)),
    ])
    .unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].len(), big, "one element goes bare");
    assert!(out.iter().all(|b| b.len() <= MAX_ENCODED_MSG_LENGTH_PQ));

    let exact = MAX_ENCODED_MSG_LENGTH_PQ - 2;
    assert_eq!(pack(vec![plain(exact)]).unwrap()[0].len(), exact);
}

#[test]
fn a_compressed_item_goes_alone_in_order() {
    let out = pack(vec![plain(5), Packed::Alone(vec![b'X'; 7]), plain(6)]).unwrap();
    assert_eq!(out, vec![vec![b'x'; 5], vec![b'X'; 7], vec![b'x'; 6]]);
}

#[test]
fn a_batch_holds_at_most_255_elements() {
    let items = (0..300).map(|_| plain(1)).collect();
    let out = pack(items).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].iter().filter(|b| **b == b'x').count(), 255);
}

#[test]
fn a_run_too_large_for_one_plain_message_goes_compressed_in_fewer() {
    // A large frame in four parts of about 13 KB, as a history page goes.
    let parts: Vec<Vec<u8>> = (0..4).map(|i| words(13_000, i)).collect();
    let out = pack(parts.iter().cloned().map(Packed::Plain).collect()).unwrap();
    assert_eq!(out.len(), 1, "four parts in one compressed message");
    assert_eq!(out[0][0], b'X');
    let want: Vec<Value> = parts
        .iter()
        .map(|p| serde_json::from_slice(p).unwrap())
        .collect();
    assert_eq!(elements(&out), want);

    // Twelve parts: more than one message holds (64 KiB of JSON at most each), in order.
    let parts: Vec<Vec<u8>> = (0..12).map(|i| words(13_000, i)).collect();
    let out = pack(parts.iter().cloned().map(Packed::Plain).collect()).unwrap();
    assert!(out.len() < 12 && out.len() >= 3, "{} messages", out.len());
    let want: Vec<Value> = parts
        .iter()
        .map(|p| serde_json::from_slice(p).unwrap())
        .collect();
    assert_eq!(elements(&out), want);
}

#[test]
fn a_burst_of_small_frames_shares_compressed_messages() {
    let frames: Vec<Vec<u8>> = (0..120).map(|i| words(600, i)).collect();
    let plain_only = frames.iter().map(Vec::len).sum::<usize>() / MAX_ENCODED_MSG_LENGTH_PQ;
    let out = pack(frames.iter().cloned().map(Packed::Plain).collect()).unwrap();
    assert!(out.len() < plain_only, "{} messages", out.len());
    let want: Vec<Value> = frames
        .iter()
        .map(|p| serde_json::from_slice(p).unwrap())
        .collect();
    assert_eq!(elements(&out), want);
}

#[test]
fn what_does_not_compress_packs_as_plain() {
    let items: Vec<Vec<u8>> = (0..10).map(|i| noise(6_000, i)).collect();
    let out = pack(items.iter().cloned().map(Packed::Plain).collect()).unwrap();
    // Two 6 000-byte elements fit a 13 380-byte message, three do not.
    assert_eq!(out.len(), 5);
    assert!(out.iter().all(|b| b[0] == b'['));
    assert!(out.iter().all(|b| b.len() <= MAX_ENCODED_MSG_LENGTH_PQ));
}
