// voice.js asks browsers to receive Opus in stereo: the fmtp line its own descriptions carry.
// Run with `node --test zaun/tests/js/*.test.mjs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { audioBitrate, stereoSdp } from "../../js/voice.js";

const sdp = (fmtp) =>
  ["v=0", "m=audio 9 UDP/TLS/RTP/SAVPF 111 63", "a=rtpmap:111 opus/48000/2", ...fmtp, "a=rtpmap:63 red/48000/2", "a=fmtp:63 111/111", ""].join("\r\n");

test("adds stereo=1 to Opus's fmtp line and nothing else", () => {
  const out = stereoSdp(sdp(["a=fmtp:111 minptime=10;useinbandfec=1"]));
  assert.match(out, /\r\na=fmtp:111 minptime=10;useinbandfec=1;stereo=1\r\n/);
  assert.match(out, /\r\na=fmtp:63 111\/111\r\n/);
  assert.equal(out.split("\r\n").length, sdp(["x"]).split("\r\n").length);
});

test("replaces stereo=0, keeps sprop-stereo, and is idempotent", () => {
  const once = stereoSdp(sdp(["a=fmtp:111 minptime=10;stereo=0;sprop-stereo=1"]));
  assert.match(once, /a=fmtp:111 minptime=10;sprop-stereo=1;stereo=1\r\n/);
  assert.equal(stereoSdp(once), once);
});

test("adds an fmtp line when Opus has none", () => {
  const out = stereoSdp(sdp([]));
  assert.match(out, /a=rtpmap:111 opus\/48000\/2\r\na=fmtp:111 stereo=1\r\n/);
});

test("leaves an SDP without Opus alone", () => {
  const plain = "v=0\r\nm=audio 9 RTP/AVP 0\r\na=rtpmap:0 PCMU/8000\r\n";
  assert.equal(stereoSdp(plain), plain);
});

test("with the channel's bitrate, asks peers to send Opus at most at it", () => {
  const out = stereoSdp(sdp(["a=fmtp:111 minptime=10;maxaveragebitrate=20000"]), 96000);
  assert.match(out, /\r\na=fmtp:111 minptime=10;stereo=1;maxaveragebitrate=96000\r\n/);
  assert.equal(stereoSdp(out, 96000), out, "idempotent");
  assert.match(stereoSdp(sdp([]), 8000), /a=fmtp:111 stereo=1;maxaveragebitrate=8000\r\n/);
  // Without one, a peer's own maxaveragebitrate is left as it is.
  const kept = stereoSdp(sdp(["a=fmtp:111 maxaveragebitrate=20000"]));
  assert.match(kept, /a=fmtp:111 maxaveragebitrate=20000;stereo=1\r\n/);
});

test("an audio sender encodes at the channel's bitrate, and is left alone when it already does", () => {
  const params = { transactionId: "t", encodings: [{ active: true }], codecs: [] };
  const set = audioBitrate(params, 64000);
  assert.deepEqual(set, { transactionId: "t", encodings: [{ active: true, maxBitrate: 64000 }], codecs: [] });
  assert.equal(audioBitrate(set, 64000), null, "already so");
  assert.equal(audioBitrate(set, 32000).encodings[0].maxBitrate, 32000);
  assert.equal(audioBitrate(params, null), null, "no bitrate yet");
  assert.equal(audioBitrate({ encodings: [] }, 64000), null, "nothing to set");
});
