// The browser's side of a voice stay, for zaun-client's WebAssembly build: one
// RTCPeerConnection per other participant, Opus only, and every encoded frame passed through
// the stay's hooks, which seal outgoing frames and open incoming ones in WebAssembly (SFrame
// with keys that never leave it). A frame the hooks give nothing for is dropped: muted,
// deafened, no key yet, or one that does not open. Signalling, keys and policy are the stay's.

/** How long ICE gathering may take before the description goes out as it is. */
const GATHER_MS = 8000;

/** Why this runtime cannot carry an encrypted voice stay, or null when it can. */
export function voiceSupport() {
  if (typeof RTCPeerConnection !== "function") {
    return "voice needs WebRTC, which this runtime does not have (use a browser, or the Rust crate)";
  }
  if (typeof RTCRtpSender.prototype.createEncodedStreams !== "function") {
    return "this browser cannot encrypt voice frames end to end (no encoded streams)";
  }
  return null;
}

function gathered(pc) {
  if (pc.iceGatheringState === "complete") return Promise.resolve();
  return new Promise((done) => {
    const timer = setTimeout(done, GATHER_MS);
    pc.addEventListener("icegatheringstatechange", () => {
      if (pc.iceGatheringState === "complete") {
        clearTimeout(timer);
        done();
      }
    });
  });
}

/** Whether a relay candidate can be had with `config` within `ms`. */
export async function probeRelay(config, ms) {
  const pc = new RTCPeerConnection({ ...config, iceTransportPolicy: "relay" });
  try {
    pc.addTransceiver("audio", { direction: "sendrecv" });
    await pc.setLocalDescription(await pc.createOffer());
    await Promise.race([gathered(pc), new Promise((done) => setTimeout(done, ms))]);
    return / typ relay /.test(pc.localDescription?.sdp ?? "");
  } catch {
    return false;
  } finally {
    pc.close();
  }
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
   * policy); `hooks` are the stay's: signal(session, json), seal(bytes), open(session, bytes),
   * connected(session), track(session, stream), failed(session, text).
   */
  constructor(config, hooks, track) {
    this.config = { ...config, bundlePolicy: "max-bundle", encodedInsertableStreams: true };
    this.hooks = hooks;
    this.track = track ?? null;
    this.links = new Map();
  }

  link(session) {
    let link = this.links.get(session);
    if (link) return link;
    const pc = new RTCPeerConnection(this.config);
    link = { pc, guarded: new Set() };
    this.links.set(session, link);
    pc.ontrack = (e) => {
      pipe(e.receiver.createEncodedStreams(), (bytes) => this.hooks.open(session, bytes));
      this.hooks.track(session, e.streams[0] ?? new MediaStream([e.track]));
    };
    pc.onconnectionstatechange = () => {
      if (pc.connectionState === "connected") this.hooks.connected(session);
      else if (pc.connectionState === "failed") this.hooks.failed(session, "a media connection failed");
    };
    return link;
  }

  /** The sender's frames go through `seal` before anything can be sent. */
  guard(link, transceiver) {
    if (link.guarded.has(transceiver)) return;
    link.guarded.add(transceiver);
    pipe(transceiver.sender.createEncodedStreams(), (bytes) => this.hooks.seal(bytes));
    opusOnly(transceiver);
    transceiver.direction = "sendrecv";
    if (this.track) transceiver.sender.replaceTrack(this.track).catch(() => {});
  }

  async open(session, offer) {
    const link = this.link(session);
    if (!offer) return;
    try {
      this.guard(link, link.pc.addTransceiver("audio", { direction: "sendrecv" }));
      await link.pc.setLocalDescription(await link.pc.createOffer());
      await gathered(link.pc);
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
          if (t.receiver.track.kind === "audio") this.guard(link, t);
        }
        await link.pc.setLocalDescription(await link.pc.createAnswer());
        await gathered(link.pc);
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

  setTrack(track) {
    this.track = track ?? null;
    for (const { pc } of this.links.values()) {
      for (const t of pc.getTransceivers()) t.sender.replaceTrack(this.track).catch(() => {});
    }
  }

  closeAll() {
    for (const { pc } of this.links.values()) pc.close();
    this.links.clear();
  }
}
