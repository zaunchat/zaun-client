//! A friend's application data in as few SimpleX messages as fit: plain `[a,b]` batches, or one
//! compressed `X` body (simplex-chat Protocol.hs `compressedBatchMsgBody_`) when a run does
//! not fit plain.

use crate::chat::Result;
use crate::chat::batch::encode_json_batch;
use crate::chat::compress::compress_body;
use crate::limits::{
    MAX_BATCH_ELEMENT_COUNT, MAX_DECOMPRESSED_MSG_LENGTH, MAX_ENCODED_MSG_LENGTH_PQ,
};

/// One item's body: its JSON, or the compressed body of one too large to share a message.
pub(super) enum Packed {
    Plain(Vec<u8>),
    Alone(Vec<u8>),
}

/// The SimpleX message bodies for `items`, in order: runs of plain JSON as `[a,b]` batches
/// within the limits (one element goes bare), each compressed body alone. A run whose batch
/// does not fit one message plain goes compressed (an `X` body) when that takes fewer
/// messages: each message costs the sender a relay round trip and the friend an ACK's, so a
/// burst of frames, or one large frame in parts, arrives sooner in fewer of them.
pub(super) fn pack(items: Vec<Packed>) -> Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    let mut run: Vec<Vec<u8>> = Vec::new();
    // `[`, `]` and a comma before every element but the first.
    let mut run_len = 2;
    for item in items {
        match item {
            Packed::Plain(json) => {
                let full = run.len() == MAX_BATCH_ELEMENT_COUNT
                    || run_len + json.len() + usize::from(!run.is_empty())
                        > MAX_DECOMPRESSED_MSG_LENGTH;
                if full && !run.is_empty() {
                    pack_run(&mut out, &std::mem::take(&mut run))?;
                    run_len = 2;
                }
                run_len += json.len() + usize::from(!run.is_empty());
                run.push(json);
            }
            Packed::Alone(body) => {
                if !run.is_empty() {
                    pack_run(&mut out, &std::mem::take(&mut run))?;
                    run_len = 2;
                }
                out.push(body);
            }
        }
    }
    if !run.is_empty() {
        pack_run(&mut out, &run)?;
    }
    Ok(out)
}

/// Tries at compressing a longer prefix of a run than fits plain, each a guess from the last
/// one's ratio.
const COMPRESS_TRIES: usize = 4;

/// The messages for `run` (at most [`MAX_DECOMPRESSED_MSG_LENGTH`] of batch and
/// [`MAX_BATCH_ELEMENT_COUNT`] elements, each fitting plain on its own), in order: while the
/// rest does not fit one plain message, the longest prefix found that fits compressed, when
/// it is longer than the one that fits plain; else that plain prefix.
fn pack_run(out: &mut Vec<Vec<u8>>, run: &[Vec<u8>]) -> Result<()> {
    let mut rest = run;
    while !rest.is_empty() {
        let plain = plain_prefix(rest);
        if plain == rest.len() {
            out.push(encode_json_batch(rest)?);
            return Ok(());
        }
        let mut n = rest.len();
        let mut packed = None;
        for _ in 0..COMPRESS_TRIES {
            if n <= plain {
                break;
            }
            let body = compress_body(&encode_json_batch(&rest[..n])?)?;
            if body.len() <= MAX_ENCODED_MSG_LENGTH_PQ {
                packed = Some((n, body));
                break;
            }
            // Fewer elements in proportion, a tenth under, and always fewer.
            let guess = n.saturating_mul(MAX_ENCODED_MSG_LENGTH_PQ * 9) / (body.len() * 10);
            n = guess.min(n - 1);
        }
        let (n, body) = match packed {
            Some(found) => found,
            None => (plain, encode_json_batch(&rest[..plain])?),
        };
        out.push(body);
        rest = &rest[n..];
    }
    Ok(())
}

/// How many of `items` fit one plain batch (at least one: each fits alone).
fn plain_prefix(items: &[Vec<u8>]) -> usize {
    let mut len = 2;
    for (i, json) in items.iter().enumerate() {
        len += json.len() + usize::from(i > 0);
        // One element goes bare, without the brackets.
        let fits = if i == 0 {
            json.len() <= MAX_ENCODED_MSG_LENGTH_PQ
        } else {
            len <= MAX_ENCODED_MSG_LENGTH_PQ
        };
        if !fits || i == MAX_BATCH_ELEMENT_COUNT {
            return i.max(1);
        }
    }
    items.len()
}

#[cfg(test)]
#[path = "pack_tests.rs"]
mod tests;
