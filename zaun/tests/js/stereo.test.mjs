// voice.js asks browsers to receive Opus in stereo: the fmtp line its own descriptions carry.
// Run with `node --test zaun/tests/js/*.test.mjs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { stereoSdp } from "../../js/voice.js";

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
