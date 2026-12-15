// The browser's side of a voice stay, for zaun-client's WebAssembly build: one
// RTCPeerConnection per other participant, and every encoded frame passed through the stay's
// hooks, which seal outgoing frames and open incoming ones in WebAssembly (SFrame with keys
// that never leave it). A frame the hooks give nothing for is dropped: muted, deafened, a
// video flag off, no key yet, or one that does not open. Signalling, keys and policy are the
// stay's.
//
// Each connection is negotiated once, with three m-lines in a fixed order: audio (Opus), the
// camera and the screen (VP8). Turning a camera or a share on or off is replaceTrack, with no
// renegotiation. The newcomer's offer says `video: true`; an answer that says it too takes
// video. An older client answers without it (and takes the video m-lines receive-only), a
// bot rejects them (port 0): neither is ever sent a video frame. The three m-lines share one
// stream id, so an older client that plays whatever stream its track event names still plays
// the audio.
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

/** Why this runtime cannot send or show encrypted camera and screen video, or null when it
 * can: voice works, and the browser has VP8. */
export function videoSupport() {
  if (typeof RTCPeerConnection !== "function") {
    return "video needs a browser's WebRTC (Node.js and Bun carry audio only)";
  }
  const why = voiceSupport();
  if (why) return why;
  if (!vp8Codecs().length) return "this browser cannot send VP8 video";
  return null;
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
  const { side, session, kind } = t.options;
  t.readable
    .pipeThrough(
      new TransformStream({
        async transform(frame, out) {
          const id = next++;
          const data = new Uint8Array(frame.data);
          const result = await new Promise((done) => {
            waiting.set(id, done);
            postMessage({ id, side, session, kind, data }, [data.buffer]);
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

/** The page's end of the transform worker: answers each frame with `answer` (Peers.frame). */
function transformWorker(answer) {
  const url = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
  const worker = new Worker(url);
  URL.revokeObjectURL(url);
  worker.onmessage = (e) => {
    const { id, side, session, kind, data } = e.data;
    const out = answer(side, session, kind, data);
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
 * folded down. A peer that honours it (another browser) encodes its mono microphone as stereo;
 * the sound is the same. With `bitrate` (the channel's, bits per second) it also asks peers to
 * send at most that (`maxaveragebitrate`), which a browser that ignores its own sender's
 * limit still follows; every participant sets that limit to the same channel bitrate
 * (`audioBitrate`).
 */
export function stereoSdp(sdp, bitrate) {
  if (typeof sdp !== "string") return sdp;
  const extra = ["stereo=1"];
  if (Number.isInteger(bitrate) && bitrate > 0) extra.push(`maxaveragebitrate=${bitrate}`);
  const ours = extra.length > 1 ? /^\s*(stereo|maxaveragebitrate)=/ : /^\s*stereo=/;
  const opus = new Set([...sdp.matchAll(/^a=rtpmap:(\d+) opus\/48000\/2\r?$/gim)].map((m) => m[1]));
  if (opus.size === 0) return sdp;
  const eol = sdp.includes("\r\n") ? "\r\n" : "\n";
  const lines = sdp.split(eol);
  const out = [];
  const done = new Set();
  for (const line of lines) {
    const fmtp = /^a=fmtp:(\d+) (.*)$/.exec(line);
    if (fmtp && opus.has(fmtp[1])) {
      const params = fmtp[2].split(";").filter((p) => !ours.test(p));
      out.push(`a=fmtp:${fmtp[1]} ${[...params, ...extra].join(";")}`);
      done.add(fmtp[1]);
      continue;
    }
    out.push(line);
  }
  // An Opus format with no fmtp line gets one, right after its rtpmap.
  for (const pt of opus) {
    if (done.has(pt)) continue;
    const at = out.findIndex((l) => l.toLowerCase().startsWith(`a=rtpmap:${pt} opus/48000/2`));
    out.splice(at + 1, 0, `a=fmtp:${pt} ${extra.join(";")}`);
  }
  return out.join(eol);
}

/** Sets `description` (a fresh offer or answer) as `pc`'s own, asking for stereo at most at
 * `bitrate`. */
function setLocalStereo(pc, description, bitrate) {
  return pc.setLocalDescription({ type: description.type, sdp: stereoSdp(description.sdp, bitrate) });
}

/** An audio sender's `params` (from getParameters) encoding at `bitrate` bits per second (the
 * channel's): the Opus encoder's target, changed live with no renegotiation. Null when there
 * is nothing to set (no bitrate yet, no encoding, or already so). */
export function audioBitrate(params, bitrate) {
  if (!Number.isInteger(bitrate) || bitrate <= 0 || !params?.encodings?.length) return null;
  if (params.encodings[0].maxBitrate === bitrate) return null;
  const encodings = [{ ...params.encodings[0], maxBitrate: bitrate }, ...params.encodings.slice(1)];
  return { ...params, encodings };
}

function opusOnly(transceiver) {
  const codecs = RTCRtpReceiver.getCapabilities?.("audio")?.codecs ?? [];
  const opus = codecs.filter((c) => c.mimeType.toLowerCase() === "audio/opus");
  if (opus.length > 0) transceiver.setCodecPreferences?.(opus);
}

/** VP8 and its retransmission format: the one video codec, which every browser with encoded
 * transforms sends and decodes in software, and whose depacketizer needs only the frame's
 * first bit (video.rs in the stay). */
function vp8Codecs() {
  const codecs = globalThis.RTCRtpReceiver?.getCapabilities?.("video")?.codecs ?? [];
  const vp8 = codecs.filter((c) => c.mimeType.toLowerCase() === "video/vp8");
  if (vp8.length === 0) return [];
  return [...vp8, ...codecs.filter((c) => c.mimeType.toLowerCase() === "video/rtx")];
}

/** The two video kinds, in their m-line order. */
const VIDEO_KINDS = ["camera", "screen"];

/** RTP header extensions that say something about the video itself (screen or camera, colour
 * space, capture and encode times, layer structure) to whoever sees the RTP headers, which
 * SRTP leaves in the clear: none is needed to send or show it. */
const VIDEO_EXTENSIONS_DROPPED = [
  "http://www.webrtc.org/experiments/rtp-hdrext/video-content-type",
  "http://www.webrtc.org/experiments/rtp-hdrext/video-timing",
  "http://www.webrtc.org/experiments/rtp-hdrext/color-space",
  "http://www.webrtc.org/experiments/rtp-hdrext/abs-capture-time",
  "http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00",
  "https://aomedia.org/experiments/rtp-hdrext/dependency-descriptor",
  "urn:3gpp:video-orientation",
  "urn:ietf:params:rtp-hdrext:sdes:rtp-stream-id",
  "urn:ietf:params:rtp-hdrext:sdes:repaired-rtp-stream-id",
];

/** `sdp` without the video header extensions above, so the far side never agrees to them. */
export function quietVideoSdp(sdp) {
  if (typeof sdp !== "string") return sdp;
  const eol = sdp.includes("\r\n") ? "\r\n" : "\n";
  return sdp
    .split(eol)
    .filter((line) => {
      const ext = /^a=extmap:\d+(?:\/\w+)? (\S+)/.exec(line);
      return !ext || !VIDEO_EXTENSIONS_DROPPED.includes(ext[1]);
    })
    .join(eol);
}

/**
 * The encoding limits for `kind` video sent to each of `peers` other participants, from a
 * track of `width` × `height`: in a mesh every peer gets its own encode and its own copy, so
 * both bitrate and frame rate come down as the call grows. A camera is sent at most 640×360
 * (motion first); a screen at most 1920×1080 at a low frame rate, its detail kept
 * (`maintain-resolution`) and only lowered past four peers.
 */
export function videoLimits(kind, peers, width = 0, height = 0) {
  const n = Math.max(1, peers);
  const fit = (w, h) => Math.max(1, width > 0 && height > 0 ? Math.max(width / w, height / h) : 1);
  if (kind === "camera") {
    const maxBitrate = n <= 2 ? 600_000 : n <= 4 ? 400_000 : 250_000;
    const maxFramerate = n <= 2 ? 30 : n <= 4 ? 24 : 15;
    return { maxBitrate, maxFramerate, scaleResolutionDownBy: fit(640, 360), degradationPreference: "balanced" };
  }
  const maxBitrate = n <= 2 ? 1_500_000 : n <= 4 ? 1_000_000 : 600_000;
  const maxFramerate = n <= 2 ? 15 : n <= 4 ? 10 : 5;
  const [w, h] = n <= 4 ? [1920, 1080] : [1280, 720];
  return { maxBitrate, maxFramerate, scaleResolutionDownBy: fit(w, h), degradationPreference: "maintain-resolution" };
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
   * open(session, bytes), sealVideo(session, kind, bytes), openVideo(session, kind, bytes),
   * connected(session), track(session, stream), video(session, kind, stream | null),
   * failed(session, text).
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
    /** The channel's Opus bitrate, bits per second (setBitrate); null until the stay says. */
    this.bitrate = null;
    /** This member's camera and screen tracks, sent to every link that takes video. */
    this.video = { camera: null, screen: null };
    /** One stream id for the three m-lines (see the top of this file). */
    this.msid = new MediaStream();
    this.links = new Map();
    this.worker = this.api === "script" ? transformWorker((...a) => this.frame(...a)) : null;
  }

  /** One frame through the hooks: sealed on the way out, opened on the way in; a video frame
   * that opens shows its stream, the first time since it was hidden. */
  frame(side, session, kind, data) {
    try {
      if (kind === "audio") return side === "send" ? this.hooks.seal(session, data) : this.hooks.open(session, data);
      if (side === "send") return this.hooks.sealVideo(session, kind, data);
      const out = this.hooks.openVideo(session, kind, data);
      if (out) this.show(session, kind);
      return out;
    } catch {
      return undefined;
    }
  }

  /** `session`'s `kind` video is coming in: the application hears of its stream once. */
  show(session, kind) {
    const link = this.links.get(session);
    const v = link?.incoming[kind];
    if (!v || v.shown || !v.stream) return;
    v.shown = true;
    this.hooks.video(session, kind, v.stream);
  }

  /** `session`'s `kind` video ended (its flag went off, or the link closes). */
  hideVideo(session, kind) {
    const v = this.links.get(session)?.incoming[kind];
    if (!v?.shown) return;
    v.shown = false;
    this.hooks.video(session, kind, null);
  }

  /** The kind of `transceiver` on `pc`: "audio", or the camera and the screen by the order of
   * the video m-lines; null for any further one. */
  kindOf(pc, transceiver) {
    if (transceiver.receiver.track.kind === "audio") return "audio";
    const at = pc.getTransceivers().filter((t) => t.receiver.track.kind === "video").indexOf(transceiver);
    return VIDEO_KINDS[at] ?? null;
  }

  /** Frames from `receiver` are opened before they are decoded. With the standard API this
   * is done when the transceiver is made: Chromium never runs a receiver transform that the
   * offering side sets on `track`. */
  guardReceiver(session, link, receiver, kind) {
    if (link.receivers.has(receiver)) return;
    link.receivers.add(receiver);
    if (this.api === "script") {
      receiver.transform = new RTCRtpScriptTransform(this.worker, { side: "recv", session, kind });
    } else {
      pipe(receiver.createEncodedStreams(), (bytes) => this.frame("recv", session, kind, bytes));
    }
  }

  /** Frames to `sender` are sealed before they are sent. */
  guardSender(session, sender, kind) {
    if (this.api === "script") {
      sender.transform = new RTCRtpScriptTransform(this.worker, { side: "send", session, kind });
    } else {
      pipe(sender.createEncodedStreams(), (bytes) => this.frame("send", session, kind, bytes));
    }
  }

  link(session) {
    let link = this.links.get(session);
    if (link) return link;
    const pc = new RTCPeerConnection(this.config);
    link = {
      pc,
      guarded: new Set(),
      receivers: new Set(),
      /** Both sides said video: this member's camera and screen are sent on it. */
      video: false,
      /** The peer's camera and screen: their stream, and whether the application has it. */
      incoming: { camera: { stream: null, shown: false }, screen: { stream: null, shown: false } },
    };
    this.links.set(session, link);
    pc.ontrack = (e) => {
      const kind = this.kindOf(pc, e.transceiver);
      if (!kind) return;
      this.guardReceiver(session, link, e.receiver, kind);
      if (kind === "audio") this.hooks.track(session, new MediaStream([e.track]));
      else link.incoming[kind].stream ??= new MediaStream([e.track]);
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "connected") this.hooks.connected(session);
      else if (pc.connectionState === "failed") this.hooks.failed(session, "a media connection failed");
    };
    return link;
  }

  /** The sender's frames go through `seal` before anything can be sent: the transform is in
   * place before any track is. */
  guard(session, link, transceiver, kind) {
    if (link.guarded.has(transceiver)) return;
    link.guarded.add(transceiver);
    this.guardSender(session, transceiver.sender, kind);
    if (this.api === "script") this.guardReceiver(session, link, transceiver.receiver, kind);
    if (kind === "audio") {
      opusOnly(transceiver);
    } else {
      transceiver.setCodecPreferences?.(vp8Codecs());
      link.incoming[kind].stream ??= new MediaStream([transceiver.receiver.track]);
    }
    transceiver.direction = "sendrecv";
    if (kind === "audio" && this.track) transceiver.sender.replaceTrack(this.track).catch(() => {});
  }

  /** The link's sender for `kind` video, once both sides took video on it. */
  videoSender(link, kind) {
    if (!link.video) return null;
    const t = link.pc.getTransceivers().find((t) => !t.stopped && this.kindOf(link.pc, t) === kind);
    return t && link.guarded.has(t) ? t.sender : null;
  }

  /** Sends this member's camera and screen on `link`, now that it takes video. */
  sendVideo(link) {
    for (const kind of VIDEO_KINDS) {
      const sender = this.videoSender(link, kind);
      if (sender && this.video[kind]) sender.replaceTrack(this.video[kind]).catch(() => {});
    }
    this.limit();
  }

  /** Encodes this member's audio at `bitrate` bits per second (the channel's), on every link
   * now and on each one made later. */
  setBitrate(bitrate) {
    this.bitrate = bitrate;
    for (const link of this.links.values()) this.limitAudio(link);
  }

  /** The link's audio sender encodes at the channel's bitrate (audioBitrate). */
  limitAudio(link) {
    for (const t of link.pc.getTransceivers()) {
      if (t.stopped || !link.guarded.has(t) || this.kindOf(link.pc, t) !== "audio") continue;
      const params = audioBitrate(t.sender.getParameters(), this.bitrate);
      if (params) t.sender.setParameters(params).catch(() => {});
    }
  }

  /** Each video sender's limits for the size of the call (videoLimits). */
  limit() {
    const peers = [...this.links.values()].filter((l) => l.video).length;
    for (const link of this.links.values()) {
      for (const kind of VIDEO_KINDS) {
        const sender = this.videoSender(link, kind);
        const track = this.video[kind];
        if (!sender || !track) continue;
        const { width, height } = track.getSettings?.() ?? {};
        const { degradationPreference, ...encoding } = videoLimits(kind, peers, width, height);
        const params = sender.getParameters();
        if (!params.encodings?.length) continue;
        params.encodings[0] = { ...params.encodings[0], ...encoding };
        // A browser that refuses the preference still takes the limits.
        sender
          .setParameters({ ...params, degradationPreference })
          .catch(() => sender.setParameters(params))
          .catch(() => {});
      }
    }
  }

  async open(session, offer) {
    const link = this.link(session);
    if (!offer) return;
    try {
      const pc = link.pc;
      this.guard(session, link, pc.addTransceiver("audio", { direction: "sendrecv", streams: [this.msid] }), "audio");
      const video = !videoSupport();
      if (video) {
        for (const kind of VIDEO_KINDS) {
          this.guard(session, link, pc.addTransceiver("video", { direction: "sendrecv", streams: [this.msid] }), kind);
        }
      }
      await setLocalStereo(pc, await pc.createOffer(), this.bitrate);
      await gathered(pc, this.config);
      const sdp = quietVideoSdp(pc.localDescription.sdp);
      this.hooks.signal(session, JSON.stringify(video ? { t: "offer", sdp, video: true } : { t: "offer", sdp }));
    } catch {
      this.hooks.failed(session, "an offer could not be made");
    }
  }

  async signal(session, json) {
    const link = this.links.get(session);
    if (!link) return;
    const s = JSON.parse(json);
    const pc = link.pc;
    try {
      if (s.t === "offer") {
        await pc.setRemoteDescription({ type: "offer", sdp: s.sdp });
        let video = 0;
        for (const t of pc.getTransceivers()) {
          const kind = this.kindOf(pc, t);
          if (kind === "audio") this.guard(session, link, t, kind);
          // Video only from a peer that said so, in a browser that can: any other video
          // m-line is rejected, so nothing arrives on it unopened.
          else if (kind && s.video && !videoSupport()) {
            this.guard(session, link, t, kind);
            video++;
          } else t.stop();
        }
        await setLocalStereo(pc, await pc.createAnswer(), this.bitrate);
        this.limitAudio(link);
        await gathered(pc, this.config);
        link.video = video === VIDEO_KINDS.length;
        const sdp = quietVideoSdp(pc.localDescription.sdp);
        this.hooks.signal(session, JSON.stringify(link.video ? { t: "answer", sdp, video: true } : { t: "answer", sdp }));
        if (link.video) this.sendVideo(link);
      } else if (s.t === "answer") {
        await pc.setRemoteDescription({ type: "answer", sdp: s.sdp });
        this.limitAudio(link);
        // An older client takes the video m-lines without sending (no `video`), a bot rejects
        // them: either way this member's video is never sent to it.
        link.video = Boolean(s.video) && VIDEO_KINDS.every((k) => this.videoSenderOf(pc, link, k));
        if (link.video) this.sendVideo(link);
      } else if (s.t === "candidate") {
        await pc.addIceCandidate({ candidate: s.c, sdpMLineIndex: 0 });
      }
    } catch {
      this.hooks.failed(session, `a peer's ${s.t} was refused`);
    }
  }

  /** Whether `pc` has a live, guarded `kind` video transceiver. */
  videoSenderOf(pc, link, kind) {
    const t = pc.getTransceivers().find((t) => this.kindOf(pc, t) === kind);
    return Boolean(t && !t.stopped && t.currentDirection !== "stopped" && link.guarded.has(t));
  }

  close(session) {
    const link = this.links.get(session);
    if (!link) return;
    for (const kind of VIDEO_KINDS) this.hideVideo(session, kind);
    link.pc.close();
    this.links.delete(session);
    this.limit();
  }

  sendFrame() {
    throw new Error("a browser sends a track: use setTrack");
  }

  setTrack(track) {
    this.track = track ?? null;
    for (const { pc } of this.links.values()) {
      for (const t of pc.getTransceivers()) {
        if (!t.stopped && this.kindOf(pc, t) === "audio") t.sender.replaceTrack(this.track).catch(() => {});
      }
    }
  }

  /** Sends `track` as this member's `kind` video on every link that takes video, or stops it
   * with null. The stay has announced the flag first (and clears it after a stop). */
  setVideo(kind, track) {
    if (!VIDEO_KINDS.includes(kind)) throw new Error(`no video kind ${kind}`);
    if (track && track.kind !== "video") throw new Error("not a video track");
    // A screen share keeps its detail: text and lines over motion.
    if (track && kind === "screen" && !track.contentHint) track.contentHint = "detail";
    this.video[kind] = track ?? null;
    for (const link of this.links.values()) {
      const sender = this.videoSender(link, kind);
      if (sender) sender.replaceTrack(this.video[kind]).catch(() => {});
    }
    this.limit();
  }

  closeAll() {
    for (const session of [...this.links.keys()]) this.close(session);
    this.worker?.terminate();
    this.worker = null;
  }
}
