//! Ogg Opus (RFC 7845) demuxing and Opus packet timing (RFC 6716 §3.1): what an
//! [`AudioResource`](super::AudioResource) reads from a `.opus`/`.ogg` file or from ffmpeg.
//!
//! The input is the bot owner's choice of file, so everything is bounded: a page is at most
//! the 65 307 bytes the format allows, an audio packet at most [`PACKET_MAX`] bytes, and the
//! comment header (which can hold cover art) is skipped without being kept. Pages whose CRC
//! does not match are refused. Chained streams play one after another; pages of other logical
//! streams (a video track) are ignored.

use std::collections::VecDeque;
use std::io::{self, Read};

/// The largest Opus packet kept: 120 ms of the largest frames (RFC 6716 §3.2.5 allows
/// 6 × 1275 bytes plus framing).
pub(crate) const PACKET_MAX: usize = 7_680;

/// Samples (at 48 kHz) one Opus packet holds, from its TOC byte; `None` for a malformed one.
pub(crate) fn packet_samples(packet: &[u8]) -> Option<u32> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame: u32 = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
        12..=15 => [480, 960][usize::from(config % 2)],
        _ => [120, 240, 480, 960][usize::from(config % 4)],
    };
    let frames = match toc & 0b11 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(*packet.get(1)? & 0x3f),
    };
    let samples = frame * frames;
    // At most 120 ms per packet.
    (frames > 0 && samples <= 5_760).then_some(samples)
}

/// Ogg's CRC-32 (polynomial 0x04c11db7, not reflected, initial value 0).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in bytes {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn bad(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Where the locked logical stream is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Waiting for an `OpusHead` (a new stream begins).
    Head,
    /// `OpusTags` next, skipped.
    Tags,
    /// Audio packets.
    Audio,
}

/// Opus packets out of an Ogg stream.
pub(crate) struct OggOpus<R> {
    r: R,
    serial: Option<u32>,
    stage: Stage,
    /// The packet being put together across segments and pages.
    partial: Vec<u8>,
    /// The current packet is being skipped (the comment header).
    skipping: bool,
    ready: VecDeque<Vec<u8>>,
    ended: bool,
    /// An Opus stream was found at all.
    found: bool,
}

impl<R: Read> OggOpus<R> {
    pub(crate) const fn new(r: R) -> Self {
        Self {
            r,
            serial: None,
            stage: Stage::Head,
            partial: Vec::new(),
            skipping: false,
            ready: VecDeque::new(),
            ended: false,
            found: false,
        }
    }

    /// The next audio packet, or `None` at the end of the input.
    pub(crate) fn next_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(p) = self.ready.pop_front() {
                return Ok(Some(p));
            }
            if self.ended || !self.page()? {
                self.ended = true;
                if !self.found {
                    return Err(bad("no Ogg Opus stream in the input"));
                }
                return Ok(None);
            }
        }
    }

    /// Reads one page; `false` at a clean end of input.
    fn page(&mut self) -> io::Result<bool> {
        let mut header = [0u8; 27];
        match read_full(&mut self.r, &mut header)? {
            0 => return Ok(false),
            27 => {}
            _ => return Err(bad("truncated Ogg page")),
        }
        if &header[..4] != b"OggS" || header[4] != 0 {
            return Err(bad("not an Ogg page"));
        }
        let kind = header[5];
        let serial = u32::from_le_bytes([header[14], header[15], header[16], header[17]]);
        let crc = u32::from_le_bytes([header[22], header[23], header[24], header[25]]);
        let mut lacing = vec![0u8; usize::from(header[26])];
        if read_full(&mut self.r, &mut lacing)? != lacing.len() {
            return Err(bad("truncated Ogg page"));
        }
        let size: usize = lacing.iter().map(|&l| usize::from(l)).sum();
        let mut body = vec![0u8; size];
        if read_full(&mut self.r, &mut body)? != size {
            return Err(bad("truncated Ogg page"));
        }
        let mut whole = Vec::with_capacity(27 + lacing.len() + size);
        whole.extend_from_slice(&header);
        whole[22..26].fill(0);
        whole.extend_from_slice(&lacing);
        whole.extend_from_slice(&body);
        if crc32(&whole) != crc {
            return Err(bad("an Ogg page failed its CRC"));
        }

        let begins = kind & 0x02 != 0;
        let ends = kind & 0x04 != 0;
        let continued = kind & 0x01 != 0;
        match self.serial {
            None if begins && body.starts_with(b"OpusHead") => {
                self.serial = Some(serial);
                self.found = true;
                self.stage = Stage::Head;
                self.partial.clear();
                self.skipping = false;
            }
            Some(s) if s == serial => {}
            // Another logical stream (not Opus), or one that never began properly.
            _ => return Ok(true),
        }
        if !continued {
            self.partial.clear();
            self.skipping = false;
        }
        let mut at = 0;
        for &l in &lacing {
            let seg = &body[at..at + usize::from(l)];
            at += usize::from(l);
            if !self.skipping {
                if self.partial.len() + seg.len() > PACKET_MAX {
                    if self.stage == Stage::Tags {
                        // The comment header may be large (cover art): drop it as it goes.
                        self.skipping = true;
                        self.partial.clear();
                    } else {
                        return Err(bad("an Opus packet is larger than any valid one"));
                    }
                } else {
                    self.partial.extend_from_slice(seg);
                }
            }
            if l < 255 {
                let packet = std::mem::take(&mut self.partial);
                self.skipping = false;
                self.packet(packet)?;
            }
        }
        if ends {
            // A chained stream may follow.
            self.serial = None;
            self.partial.clear();
            self.skipping = false;
        }
        Ok(true)
    }

    fn packet(&mut self, packet: Vec<u8>) -> io::Result<()> {
        match self.stage {
            Stage::Head => {
                if !packet.starts_with(b"OpusHead") || packet.len() < 19 {
                    return Err(bad("not an Ogg Opus stream (no OpusHead)"));
                }
                self.stage = Stage::Tags;
            }
            Stage::Tags => self.stage = Stage::Audio,
            Stage::Audio => {
                if !packet.is_empty() {
                    self.ready.push_back(packet);
                }
            }
        }
        Ok(())
    }
}

/// Fills `buf` unless the input ends first; the number of bytes read.
fn read_full(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// One Ogg page holding `packets` (each ending on this page unless `open_end`).
    pub(crate) fn page(
        serial: u32,
        seq: u32,
        kind: u8,
        packets: &[&[u8]],
        open_end: bool,
    ) -> Vec<u8> {
        let mut lacing = Vec::new();
        let mut body = Vec::new();
        for (i, p) in packets.iter().enumerate() {
            let mut left = p.len();
            loop {
                let l = left.min(255);
                lacing.push(u8::try_from(l).unwrap());
                left -= l;
                if l < 255 {
                    break;
                }
                if left == 0 {
                    if !(open_end && i == packets.len() - 1) {
                        lacing.push(0);
                    }
                    break;
                }
            }
            body.extend_from_slice(p);
        }
        let mut h = Vec::new();
        h.extend_from_slice(b"OggS");
        h.push(0);
        h.push(kind);
        h.extend_from_slice(&0u64.to_le_bytes());
        h.extend_from_slice(&serial.to_le_bytes());
        h.extend_from_slice(&seq.to_le_bytes());
        h.extend_from_slice(&[0; 4]);
        h.push(u8::try_from(lacing.len()).unwrap());
        h.extend_from_slice(&lacing);
        h.extend_from_slice(&body);
        let crc = crc32(&h);
        h[22..26].copy_from_slice(&crc.to_le_bytes());
        h
    }

    pub(crate) fn head() -> Vec<u8> {
        let mut h = b"OpusHead".to_vec();
        h.extend_from_slice(&[1, 2, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0, 0]);
        h
    }

    /// An Ogg Opus stream of `n` 20 ms CELT packets saying `i`.
    pub(crate) fn stream(serial: u32, n: u8) -> Vec<u8> {
        let mut out = page(serial, 0, 0x02, &[&head()], false);
        out.extend(page(serial, 1, 0, &[b"OpusTags\0\0\0\0\0\0\0\0"], false));
        for i in 0..n {
            let kind = if i + 1 == n { 0x04 } else { 0 };
            out.extend(page(serial, u32::from(i) + 2, kind, &[&[0xfc, i]], false));
        }
        out
    }

    fn all(bytes: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let mut d = OggOpus::new(bytes);
        let mut out = Vec::new();
        while let Some(p) = d.next_packet()? {
            out.push(p);
        }
        Ok(out)
    }

    #[test]
    fn toc_bytes_give_each_packets_duration() {
        assert_eq!(packet_samples(&[0xfc]), Some(960)); // CELT FB 20 ms, one frame
        assert_eq!(packet_samples(&[0xf8, 0xff, 0xfe]), Some(960)); // the silence frame
        assert_eq!(packet_samples(&[0xe0]), Some(120)); // CELT 2.5 ms
        assert_eq!(packet_samples(&[0x08]), Some(960)); // SILK 20 ms
        assert_eq!(packet_samples(&[0x18]), Some(2880)); // SILK 60 ms
        assert_eq!(packet_samples(&[0x68]), Some(960)); // hybrid 20 ms
        assert_eq!(packet_samples(&[0xfd]), Some(1920)); // two frames
        assert_eq!(packet_samples(&[0xff, 0x03]), Some(2880)); // three, code 3
        assert_eq!(packet_samples(&[0xff, 0x07]), None); // 140 ms is too long
        assert_eq!(packet_samples(&[0xff, 0x00]), None);
        assert_eq!(packet_samples(&[0xff]), None);
        assert_eq!(packet_samples(&[]), None);
    }

    #[test]
    fn packets_come_out_without_the_headers_and_chained_streams_follow() {
        let mut bytes = stream(7, 3);
        bytes.extend(stream(8, 2));
        let got = all(&bytes).unwrap();
        assert_eq!(
            got,
            vec![
                vec![0xfc, 0],
                vec![0xfc, 1],
                vec![0xfc, 2],
                vec![0xfc, 0],
                vec![0xfc, 1]
            ]
        );
    }

    #[test]
    fn a_packet_split_over_pages_and_a_huge_comment_header_are_handled() {
        let big: Vec<u8> = std::iter::once(0xfc)
            .chain((0..600).map(|i| (i % 251) as u8))
            .collect();
        let tags: Vec<u8> = b"OpusTags"
            .iter()
            .copied()
            .chain(std::iter::repeat_n(7, 60_000))
            .collect();
        let mut bytes = page(1, 0, 0x02, &[&head()], false);
        bytes.extend(page(1, 1, 0, &[&tags[..29_835]], true));
        bytes.extend(page(1, 2, 0x01, &[&tags[29_835..]], false));
        bytes.extend(page(1, 3, 0, &[&big[..510]], true));
        bytes.extend(page(1, 4, 0x01 | 0x04, &[&big[510..]], false));
        assert_eq!(all(&bytes).unwrap(), vec![big]);
    }

    #[test]
    fn bad_input_is_refused_not_trusted() {
        let good = stream(1, 2);
        // Truncated.
        assert!(all(&good[..good.len() - 1]).is_err());
        // A flipped byte fails the CRC.
        let mut flipped = good.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(all(&flipped).is_err());
        // Not Opus.
        let vorbis = page(1, 0, 0x02, &[b"\x01vorbis\0\0\0\0\0\0\0\0\0\0\0\0"], false);
        assert!(all(&vorbis).is_err());
        assert!(all(b"RIFF....WAVEfmt ").is_err());
        // An audio packet larger than any Opus packet.
        let huge = vec![0xfc; PACKET_MAX + 1];
        let mut bytes = page(1, 0, 0x02, &[&head()], false);
        bytes.extend(page(1, 1, 0, &[b"OpusTags"], false));
        bytes.extend(page(1, 2, 0x04, &[&huge], false));
        assert!(all(&bytes).is_err());
        // Pages of another logical stream are ignored.
        let mut mixed = stream(1, 1);
        mixed.splice(0..0, page(9, 0, 0x02, &[b"\x80theora"], false));
        assert_eq!(all(&mixed).unwrap().len(), 1);
        assert!(all(b"").is_err(), "no Opus stream at all");
    }
}
