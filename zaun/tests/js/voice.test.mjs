// What VoiceConnection.play reads in Node.js and Bun: Opus packets out of an Ogg Opus file, and
// how long each is. Run `scripts/build-zaun-js.sh`, then `node --test zaun/tests/js/*.test.mjs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as raw from "../../pkg/node/zaun_client.js";

// Ogg's CRC-32: polynomial 0x04c11db7, not reflected, initial value 0.
function crc32(bytes) {
  let crc = 0;
  for (const b of bytes) {
    crc ^= b << 24;
    for (let i = 0; i < 8; i++) crc = crc & 0x80000000 ? (crc << 1) ^ 0x04c11db7 : crc << 1;
  }
  return crc >>> 0;
}

/** One Ogg page of stream 7 holding `packets` (each under 255 bytes). */
function page(seq, flags, packets) {
  const body = packets.flatMap((p) => [...p]);
  const head = new Uint8Array(27 + packets.length);
  const v = new DataView(head.buffer);
  head.set([0x4f, 0x67, 0x67, 0x53]); // "OggS"
  head[5] = flags;
  v.setUint32(14, 7, true); // serial
  v.setUint32(18, seq, true);
  head[26] = packets.length;
  packets.forEach((p, i) => (head[27 + i] = p.length));
  const out = new Uint8Array([...head, ...body]);
  new DataView(out.buffer).setUint32(22, crc32(out), true);
  return out;
}

const text = (s) => [...new TextEncoder().encode(s)];
const opusHead = new Uint8Array([...text("OpusHead"), 1, 2, 0x38, 1, 0x80, 0xbb, 0, 0, 0, 0, 0]);
const opusTags = new Uint8Array([...text("OpusTags"), 4, 0, 0, 0, ...text("zaun"), 0, 0, 0, 0]);
// CELT fullband 20 ms, one frame (TOC 0xfc), then any bytes.
const audio = [1, 2, 3].map((n) => new Uint8Array([0xfc, n, n, n]));
const file = new Uint8Array([
  ...page(0, 0x02, [opusHead]),
  ...page(1, 0, [opusTags]),
  ...page(2, 0x04, audio),
]);

test("an Ogg Opus file gives its audio packets in order, headers skipped", () => {
  const packets = raw.opusPackets(file);
  assert.equal(packets.length, 3);
  packets.forEach((p, i) => assert.deepEqual([...p], [...audio[i]]));
  assert.equal(raw.opusSamples(packets[0]), 960, "20 ms at 48 kHz");
  assert.equal(raw.opusSamples(new Uint8Array([])), 0, "not Opus");
});

test("a damaged page or a file that is not Ogg Opus is refused", () => {
  const damaged = file.slice();
  damaged[damaged.length - 1] ^= 1;
  assert.throws(() => raw.opusPackets(damaged));
  assert.throws(() => raw.opusPackets(new TextEncoder().encode("not an ogg file at all")));
});
