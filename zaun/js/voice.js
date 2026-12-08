// The browser's side of a voice stay, for zaun-client's WebAssembly build: one
// RTCPeerConnection per other participant, Opus only, and every encoded frame passed through
// the stay's hooks, which seal outgoing frames and open incoming ones in WebAssembly (SFrame
// with keys that never leave it). A frame the hooks give nothing for is dropped: muted,
// deafened, no key yet, or one that does not open. Signalling, keys and policy are the stay's.
//
// Frames reach the hooks through WebRTC Encoded Transform: the standard RTCRtpScriptTransform
// (Firefox, Safari, recent Chromium), whose worker hands each frame to this thread and back,
// or Chromium's older createEncodedStreams. The worker comes from a blob: URL, so a page with
// a Content-Security-Policy needs `worker-src blob:`.

/** How long ICE gathering may take before the description goes out as it is. */
const GATHER_MS = 8000;
/** How long the other candidates get once the first one that can carry the call is in. A
 * browser can take many seconds to call gathering complete (some never do while a TURN server
 * holds an allocation open), but a relay's UDP, TCP and TLS candidates come within about
 * 100 ms of each other. Later candidates are not sent: the ones in the description carry the
 * call. */
const SETTLE_MS = 300;

/** Where a runtime without WebRTC (Node.js, Bun) puts the transport it brings (voice-node.mjs),
 * or why it has none. */
const OTHER = Symbol.for("zaun-client.voice-transport");
const other = () => globalThis[OTHER];

/** Which encoded-transform API this runtime has: "script", "streams", or null. Tests may force
 * one with `globalThis.ZAUN_VOICE_TRANSFORM`. */
function transformApi() {
  const script = typeof RTCRtpScriptTransform === "function";
  const streams =
    typeof RTCRtpSender === "function" && typeof RTCRtpSender.prototype.createEncodedStreams === "function";
  const forced = globalThis.ZAUN_VOICE_TRANSFORM;
  if (forced === "script") return script ? "script" : null;
  if (forced === "streams") return streams ? "streams" : null;
  return script ? "script" : streams ? "streams" : null;
}

/** Why this runtime cannot carry an encrypted voice stay, or null when it can. */
export function voiceSupport() {
  if (typeof RTCPeerConnection !== "function") {
    const t = other();
    if (t?.Peers) return null;
    return (
      t?.missing ??
      "voice needs WebRTC, which this runtime does not have (use a browser, the Rust crate, or Node.js with werift)"
    );
  }
  if (!transformApi()) {
    return "this browser cannot encrypt voice frames end to end (no WebRTC Encoded Transform)";
  }
  return null;
}

// The worker of RTCRtpScriptTransform: each frame goes to the page's thread, which seals or
// opens it in WebAssembly, and comes back (or is dropped) in order.
const WORKER = `
const waiting = new Map();
let next = 0;
onmessage = (e) => {
  const done = waiting.get(e.data.id);
  if (done) {
    waiting.delete(e.data.id);
    done(e.data.out);
  }
};
onrtctransform = (event) => {
  const t = event.transformer;
  const { side, session } = t.options;
  t.readable
    .pipeThrough(
      new TransformStream({
        async transform(frame, out) {
          const id = next++;
          const data = new Uint8Array(frame.data);
          const result = await new Promise((done) => {
            waiting.set(id, done);
            postMessage({ id, side, session, data }, [data.buffer]);
          });
          if (result) {
            frame.data = result.buffer;
            out.enqueue(frame);
          }
        },
      }),
    )
    .pipeTo(t.writable)
    .catch(() => {});
};
`;

/** The page's end of the transform worker: answers each frame with the hooks. */
function transformWorker(hooks) {
  const url = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
  const worker = new Worker(url);
  URL.revokeObjectURL(url);
  worker.onmessage = (e) => {
    const { id, side, session, data } = e.data;
    let out;
    try {
      out = side === "send" ? hooks.seal(session, data) : hooks.open(session, data);
    } catch {
      out = undefined;
    }
    const copy = out ? new Uint8Array(out) : undefined;
    worker.postMessage({ id, out: copy }, copy ? [copy.buffer] : []);
  };
  return worker;
}

/** The candidate type a description waits for: a relay one when `config` has a TURN server
 * (or allows only relays), a server-reflexive one when it has only STUN, else any. */
export function wantedCandidate(config) {
  const urls = (config?.iceServers ?? []).flatMap((s) => (Array.isArray(s.urls) ? s.urls : [s.urls]));
  if (config?.iceTransportPolicy === "relay" || urls.some((u) => /^turns?:/i.test(u ?? ""))) return "relay";
  if (urls.some((u) => /^stuns?:/i.test(u ?? ""))) return "srflx";
  return null;
}

/** Whether `line` (a candidate, with or without `a=`) is of the type `want` (null: any). */
export function candidateFits(line, want) {
  const typ = / typ (\w+)/.exec(line ?? "")?.[1];
  return typ !== undefined && (want === null || typ === want);
}

/**
 * Resolves once `pc`'s description can go out: gathering is complete, or `settle` ms after the
 * first candidate of the type `config` waits for (wantedCandidate) once the description holds
 * one (a runtime that writes candidates into it only at the end waits for that), or after
 * GATHER_MS. With `seenIsEnough` (the relay probe) the candidate's event is enough. Resolves to
 * whether such a candidate came.
 */
export function gathered(pc, config, settle = SETTLE_MS, seenIsEnough = false) {
  const want = wantedCandidate(config);
  const inDescription = () =>
    (pc.localDescription?.sdp ?? "")
      .split(/\r?\n/)
      .some((l) => l.startsWith("a=candidate:") && candidateFits(l, want));
  if (pc.iceGatheringState === "complete") return Promise.resolve(inDescription());
  return new Promise((done) => {
    let seen = false;
    let soon = null;
    let settled = false;
    const finish = () => {
      clearTimeout(timer);
      clearTimeout(soon);
      pc.removeEventListener("icegatheringstatechange", onState);
      pc.removeEventListener("icecandidate", onCandidate);
      done(seen || inDescription());
    };
    // After the settle time, the first moment the description holds a fitting candidate.
    const check = () => {
      if (settled && (seenIsEnough || inDescription())) finish();
    };
    const found = () => {
      seen = true;
      soon ??= setTimeout(() => {
        settled = true;
        check();
      }, settle);
      check();
    };
    const onState = () => {
      if (pc.iceGatheringState === "complete") finish();
    };
    const onCandidate = (e) => {
      if (e.candidate && candidateFits(e.candidate.candidate, want)) found();
    };
    const timer = setTimeout(finish, GATHER_MS);
    pc.addEventListener("icegatheringstatechange", onState);
    pc.addEventListener("icecandidate", onCandidate);
    // Candidates gathered before this was called are in the description already.
    if (inDescription()) found();
  });
}

/** Whether a relay candidate can be had with `config` within `ms`: the first one answers. */
export async function probeRelay(config, ms) {
  if (typeof RTCPeerConnection !== "function") return other().probeRelay(config, ms);
  const relayOnly = { ...config, iceTransportPolicy: "relay" };
  const pc = new RTCPeerConnection(relayOnly);
  try {
    pc.addTransceiver("audio", { direction: "sendrecv" });
    await pc.setLocalDescription(await pc.createOffer());
    return await Promise.race([gathered(pc, relayOnly, 0, true), new Promise((done) => setTimeout(() => done(false), ms))]);
  } catch {
    return false;
  } finally {
    pc.close();
  }
}

/**
 * `sdp` asking to receive Opus in stereo (`stereo=1` on each Opus format, RFC 7587 §7.1).
 * Without it a browser decodes everything as mono, so music a bot sends in stereo plays
 * folded down. A peer that honours it (another browser) encodes its mono microphone as stereo
 * at its stereo default bitrate; the sound is the same.
 */
export function stereoSdp(sdp) {
  if (typeof sdp !== "string") return sdp;
  const opus = new Set([...sdp.matchAll(/^a=rtpmap:(\d+) opus\/48000\/2\r?$/gim)].map((m) => m[1]));
  if (opus.size === 0) return sdp;
  const eol = sdp.includes("\r\n") ? "\r\n" : "\n";
  const lines = sdp.split(eol);
  const out = [];
  const done = new Set();
  for (const line of lines) {
    const fmtp = /^a=fmtp:(\d+) (.*)$/.exec(line);
    if (fmtp && opus.has(fmtp[1])) {
      const params = fmtp[2].split(";").filter((p) => !/^\s*stereo=/.test(p));
      out.push(`a=fmtp:${fmtp[1]} ${[...params, "stereo=1"].join(";")}`);
      done.add(fmtp[1]);
      continue;
    }
    out.push(line);
  }
  // An Opus format with no fmtp line gets one, right after its rtpmap.
  for (const pt of opus) {
    if (done.has(pt)) continue;
    const at = out.findIndex((l) => l.toLowerCase().startsWith(`a=rtpmap:${pt} opus/48000/2`));
    out.splice(at + 1, 0, `a=fmtp:${pt} stereo=1`);
  }
  return out.join(eol);
}

/** Sets `description` (a fresh offer or answer) as `pc`'s own, asking for stereo. */
function setLocalStereo(pc, description) {
  return pc.setLocalDescription({ type: description.type, sdp: stereoSdp(description.sdp) });
}

function opusOnly(transceiver) {
  const codecs = RTCRtpReceiver.getCapabilities?.("audio")?.codecs ?? [];
  const opus = codecs.filter((c) => c.mimeType.toLowerCase() === "audio/opus");
  if (opus.length > 0) transceiver.setCodecPreferences?.(opus);
}

/** Passes each encoded frame through `f`; nothing goes on when `f` gives nothing. */
function pipe(streams, f) {
  streams.readable
    .pipeThrough(
      new TransformStream({
        transform(frame, out) {
          const data = f(new Uint8Array(frame.data));
          if (data) {
            frame.data = data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength);
            out.enqueue(frame);
          }
        },
      }),
    )
    .pipeTo(streams.writable)
    .catch(() => {});
}

export class Peers {
  /**
   * `config` is the RTCPeerConnection configuration the stay decided (ICE servers and
   * policy); `hooks` are the stay's: signal(session, json), seal(session, bytes),
   * open(session, bytes),
   * connected(session), track(session, stream), failed(session, text).
   */
  constructor(config, hooks, track) {
    // Without WebRTC, the runtime's own transport (frames in and out, no tracks).
    if (typeof RTCPeerConnection !== "function") return new (other().Peers)(config, hooks);
    this.api = transformApi();
    this.config = { ...config, bundlePolicy: "max-bundle" };
    // Only the older API needs the connection told up front.
    if (this.api === "streams") this.config.encodedInsertableStreams = true;
    this.hooks = hooks;
    this.track = track ?? null;
    this.links = new Map();
    this.worker = this.api === "script" ? transformWorker(hooks) : null;
  }

  /** Frames from `receiver` are opened before they are decoded. With the standard API this
   * is done when the transceiver is made: Chromium never runs a receiver transform that the
   * offering side sets on `track`. */
  guardReceiver(session, link, receiver) {
    if (link.receivers.has(receiver)) return;
    link.receivers.add(receiver);
    if (this.api === "script") {
      receiver.transform = new RTCRtpScriptTransform(this.worker, { side: "recv", session });
    } else {
      pipe(receiver.createEncodedStreams(), (bytes) => this.hooks.open(session, bytes));
    }
  }

  /** Frames to `sender` are sealed before they are sent. */
  guardSender(session, sender) {
    if (this.api === "script") {
      sender.transform = new RTCRtpScriptTransform(this.worker, { side: "send", session });
    } else {
      pipe(sender.createEncodedStreams(), (bytes) => this.hooks.seal(session, bytes));
    }
  }

  link(session) {
    let link = this.links.get(session);
    if (link) return link;
    const pc = new RTCPeerConnection(this.config);
    link = { pc, guarded: new Set(), receivers: new Set() };
    this.links.set(session, link);
    pc.ontrack = (e) => {
      this.guardReceiver(session, link, e.receiver);
      this.hooks.track(session, e.streams[0] ?? new MediaStream([e.track]));
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "connected") this.hooks.connected(session);
      else if (pc.connectionState === "failed") this.hooks.failed(session, "a media connection failed");
    };
    return link;
  }

  /** The sender's frames go through `seal` before anything can be sent: the transform is in
   * place before any track is. */
  guard(session, link, transceiver) {
    if (link.guarded.has(transceiver)) return;
    link.guarded.add(transceiver);
    this.guardSender(session, transceiver.sender);
    if (this.api === "script") this.guardReceiver(session, link, transceiver.receiver);
    opusOnly(transceiver);
    transceiver.direction = "sendrecv";
    if (this.track) transceiver.sender.replaceTrack(this.track).catch(() => {});
  }

  async open(session, offer) {
    const link = this.link(session);
    if (!offer) return;
    try {
      this.guard(session, link, link.pc.addTransceiver("audio", { direction: "sendrecv" }));
      await setLocalStereo(link.pc, await link.pc.createOffer());
      await gathered(link.pc, this.config);
      this.hooks.signal(session, JSON.stringify({ t: "offer", sdp: link.pc.localDescription.sdp }));
    } catch {
      this.hooks.failed(session, "an offer could not be made");
    }
  }

  async signal(session, json) {
    const link = this.links.get(session);
    if (!link) return;
    const s = JSON.parse(json);
    try {
      if (s.t === "offer") {
        await link.pc.setRemoteDescription({ type: "offer", sdp: s.sdp });
        for (const t of link.pc.getTransceivers()) {
          if (t.receiver.track.kind === "audio") this.guard(session, link, t);
        }
        await setLocalStereo(link.pc, await link.pc.createAnswer());
        await gathered(link.pc, this.config);
        this.hooks.signal(session, JSON.stringify({ t: "answer", sdp: link.pc.localDescription.sdp }));
      } else if (s.t === "answer") {
        await link.pc.setRemoteDescription({ type: "answer", sdp: s.sdp });
      } else if (s.t === "candidate") {
        await link.pc.addIceCandidate({ candidate: s.c, sdpMLineIndex: 0 });
      }
    } catch {
      this.hooks.failed(session, `a peer's ${s.t} was refused`);
    }
  }

  close(session) {
    this.links.get(session)?.pc.close();
    this.links.delete(session);
  }

  sendFrame() {
    throw new Error("a browser sends a track: use setTrack");
  }

  setTrack(track) {
    this.track = track ?? null;
    for (const { pc } of this.links.values()) {
      for (const t of pc.getTransceivers()) t.sender.replaceTrack(this.track).catch(() => {});
    }
  }

  closeAll() {
    for (const { pc } of this.links.values()) pc.close();
    this.links.clear();
    this.worker?.terminate();
    this.worker = null;
  }
}
