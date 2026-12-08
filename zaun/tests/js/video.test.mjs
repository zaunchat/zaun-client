// What voice.js does to send video in a mesh: the header extensions it keeps out of the SDP,
// and the limits each sender gets as the call grows. Run with `node --test zaun/tests/js/*.test.mjs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { quietVideoSdp, videoLimits, videoSupport } from "../../js/voice.js";

const OFFER = [
  "v=0",
  "m=audio 9 UDP/TLS/RTP/SAVPF 111",
  "a=mid:0",
  "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level",
  "a=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid",
  "m=video 9 UDP/TLS/RTP/SAVPF 96 97",
  "a=mid:1",
  "a=extmap:3 http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
  "a=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid",
  "a=extmap:13 urn:3gpp:video-orientation",
  "a=extmap:5 http://www.webrtc.org/experiments/rtp-hdrext/video-content-type",
  "a=extmap:6/sendrecv http://www.webrtc.org/experiments/rtp-hdrext/color-space",
  "a=extmap:7 https://aomedia.org/experiments/rtp-hdrext/dependency-descriptor",
  "a=rtpmap:96 VP8/90000",
  "",
].join("\r\n");

test("the SDP sent leaves out the header extensions that describe the video", () => {
  const out = quietVideoSdp(OFFER);
  for (const gone of ["video-content-type", "color-space", "dependency-descriptor", "video-orientation"]) {
    assert.ok(!out.includes(gone), gone);
  }
  // What the call needs stays: bundling by mid, congestion control, the codecs.
  assert.equal(out.match(/sdes:mid/g).length, 2);
  assert.ok(out.includes("transport-wide-cc") && out.includes("a=rtpmap:96 VP8/90000"));
  assert.ok(out.endsWith("\r\n") && !out.includes("\r\n\r\n"));
  assert.equal(quietVideoSdp(undefined), undefined);
});

test("a camera is sent at most at 360p, a screen at 1080p, and both come down as the mesh grows", () => {
  const cam = videoLimits("camera", 1, 1280, 720);
  assert.equal(cam.scaleResolutionDownBy, 2);
  assert.equal(cam.maxFramerate, 30);
  const big = videoLimits("camera", 7, 640, 360);
  assert.equal(big.scaleResolutionDownBy, 1);
  assert.ok(big.maxBitrate < cam.maxBitrate && big.maxFramerate < cam.maxFramerate);
  const screen = videoLimits("screen", 1, 2560, 1440);
  assert.equal(screen.degradationPreference, "maintain-resolution");
  assert.ok(Math.abs(screen.scaleResolutionDownBy - 4 / 3) < 1e-9);
  assert.equal(videoLimits("screen", 1, 800, 600).scaleResolutionDownBy, 1, "never scaled up");
  assert.ok(videoLimits("screen", 7, 2560, 1440).scaleResolutionDownBy === 2, "720p past four peers");
  // A whole mesh of 8 stays within what a home uplink carries: 7 copies of each.
  const up = 7 * (videoLimits("camera", 7).maxBitrate + videoLimits("screen", 7).maxBitrate);
  assert.ok(up <= 6_000_000, `${up}`);
});

test("without WebRTC there is no video, and it says why", () => {
  assert.match(videoSupport(), /browser/);
});
