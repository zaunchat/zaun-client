// voice.js sends a description shortly after the first candidate that can carry the call,
// instead of waiting for gathering to complete (which a browser holding TURN allocations may
// never call). Run with `node --test zaun/tests/js/*.test.mjs`.
import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { candidateFits, gathered, wantedCandidate } from "../../js/voice.js";

const RELAY = "candidate:1 1 udp 41885439 203.0.113.7 50000 typ relay raddr 0.0.0.0 rport 0";
const HOST = "candidate:2 1 udp 2122260223 192.0.2.4 51000 typ host";
const SRFLX = "candidate:3 1 udp 1686052607 198.51.100.9 52000 typ srflx raddr 192.0.2.4 rport 51000";

const turn = { iceServers: [{ urls: ["turn:turn.example.net:3478?transport=udp"] }], iceTransportPolicy: "relay" };

/** A peer connection as far as `gathered` looks at one. */
class FakePc extends EventTarget {
  iceGatheringState = "gathering";
  localDescription = { sdp: "v=0\r\n" };
  /** Runtimes like werift may write candidates into the description only at the end. */
  writes = true;
  candidate(line) {
    if (this.writes) this.localDescription = { sdp: `${this.localDescription.sdp}a=${line}\r\n` };
    const e = new Event("icecandidate");
    e.candidate = { candidate: line };
    this.dispatchEvent(e);
  }
  complete() {
    this.iceGatheringState = "complete";
    this.dispatchEvent(new Event("icegatheringstatechange"));
  }
}

/** Whether `p` settled, after letting promise callbacks run. */
async function settled(p) {
  let done = false;
  p.then(() => (done = true));
  for (let i = 0; i < 5; i++) await Promise.resolve();
  return done;
}

test("which candidate a description waits for follows the configuration", () => {
  assert.equal(wantedCandidate(turn), "relay");
  assert.equal(wantedCandidate({ iceServers: [{ urls: "turns:t.example.net:443?transport=tcp" }] }), "relay");
  assert.equal(wantedCandidate({ iceServers: [{ urls: ["stun:s.example.net:3478"] }] }), "srflx");
  assert.equal(wantedCandidate({ iceServers: [] }), null);
  assert.equal(wantedCandidate(undefined), null);
  assert.ok(candidateFits(RELAY, "relay"));
  assert.ok(candidateFits(`a=${RELAY}`, "relay"));
  assert.ok(!candidateFits(HOST, "relay"));
  assert.ok(candidateFits(HOST, null));
  assert.ok(!candidateFits("", null));
});

test("goes out shortly after the first relay candidate, without waiting for complete", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    const p = gathered(pc, turn, 300);
    pc.candidate(HOST); // not one that carries a relay-only call
    mock.timers.tick(5000);
    assert.equal(await settled(p), false);
    pc.candidate(RELAY);
    mock.timers.tick(299);
    assert.equal(await settled(p), false);
    mock.timers.tick(1);
    assert.equal(await p, true);
  } finally {
    mock.timers.reset();
  }
});

test("a relay candidate already in the description counts", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    pc.localDescription = { sdp: `v=0\r\na=${RELAY}\r\n` };
    const p = gathered(pc, turn, 300);
    mock.timers.tick(300);
    assert.equal(await p, true);
  } finally {
    mock.timers.reset();
  }
});

test("gathering complete still ends the wait at once", async () => {
  const pc = new FakePc();
  const p = gathered(pc, { iceServers: [{ urls: "stun:s.example.net" }] });
  pc.candidate(HOST);
  pc.complete();
  assert.equal(await p, false);
  const later = new FakePc();
  later.candidate(SRFLX);
  later.iceGatheringState = "complete";
  assert.equal(await gathered(later, { iceServers: [{ urls: "stun:s.example.net" }] }), true);
});

test("without a fitting candidate it gives up after 8 s", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    const p = gathered(pc, turn, 300);
    mock.timers.tick(7999);
    assert.equal(await settled(p), false);
    mock.timers.tick(1);
    assert.equal(await p, false);
  } finally {
    mock.timers.reset();
  }
});

test("a runtime that writes candidates into the description late is waited for", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    pc.writes = false;
    const p = gathered(pc, turn, 300);
    pc.candidate(RELAY);
    mock.timers.tick(2000);
    assert.equal(await settled(p), false);
    pc.localDescription = { sdp: `v=0\r\na=${RELAY}\r\n` };
    pc.complete();
    assert.equal(await p, true);
  } finally {
    mock.timers.reset();
  }
});

test("a later candidate ends the wait once the description holds one", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    pc.writes = false;
    const p = gathered(pc, turn, 300);
    pc.candidate(RELAY);
    mock.timers.tick(300);
    assert.equal(await settled(p), false);
    pc.writes = true;
    pc.candidate(RELAY);
    assert.equal(await p, true);
  } finally {
    mock.timers.reset();
  }
});

test("the relay probe needs only the candidate's event", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const pc = new FakePc();
    pc.writes = false;
    const p = gathered(pc, turn, 0, true);
    pc.candidate(RELAY);
    mock.timers.tick(0);
    assert.equal(await p, true);
  } finally {
    mock.timers.reset();
  }
});
