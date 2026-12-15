// The voice transport for Node.js and Bun, which have no WebRTC of their own: werift, a
// WebRTC stack in JavaScript (an optional peer dependency, `npm install werift`). It offers
// what the browser transport in voice.js offers the stay (probeRelay and Peers), with Opus
// frames in and out instead of tracks: every frame is sealed in WebAssembly before it goes in
// an RTP packet, and every packet that arrives is opened there before the application sees
// it. Signalling, keys and policy are the stay's. Media is relayed only, as in the browser,
// unless the host and the application both allow a direct path.

/** How long ICE gathering may take before the description goes out as it is. */
const GATHER_MS = 8000;
/** How long the other candidates get once the first one that can carry the call is in (as in
 * voice.js). */
const SETTLE_MS = 300;

// voice.js is a wasm-bindgen snippet, copied on its own into the package, so these two are
// repeated here rather than imported from it.

/** The candidate type a description waits for: a relay one when `config` has a TURN server
 * (or allows only relays), a server-reflexive one when it has only STUN, else any. */
function wantedCandidate(config) {
  const urls = (config?.iceServers ?? []).flatMap((s) => (Array.isArray(s.urls) ? s.urls : [s.urls]));
  if (config?.iceTransportPolicy === "relay" || urls.some((u) => /^turns?:/i.test(u ?? ""))) return "relay";
  if (urls.some((u) => /^stuns?:/i.test(u ?? ""))) return "srflx";
  return null;
}

/** Whether `line` (a candidate, with or without `a=`) is of the type `want` (null: any). */
function candidateFits(line, want) {
  const typ = / typ (\w+)/.exec(line ?? "")?.[1];
  return typ !== undefined && (want === null || typ === want);
}
/** RTP sequence numbers wrap at 16 bits, timestamps at 32. */
const SEQ = 0x10000;
const TS = 0x100000000;

/** The transport over `werift` (the module), for voice.js to use when there is no WebRTC. */
export function nodeVoice(werift) {
  const { RTCPeerConnection, RTCRtpCodecParameters, RtpPacket, RtpHeader } = werift;

  /** werift's configuration from the stay's: its ICE servers and policy, Opus only, and none
   * of werift's defaults (its default STUN server would tell a third party this address). */
  const settings = (config) => ({
    iceServers: config.iceServers ?? [],
    iceTransportPolicy: config.iceTransportPolicy ?? "relay",
    iceUseDefaultStunServer: false,
    bundlePolicy: "max-bundle",
    codecs: {
      // stereo=1: send this side stereo; sprop-stereo=1: what it sends may be stereo (a
      // music bot's is), so a browser keeps both channels (voice.js asks for them too).
      audio: [
        new RTCRtpCodecParameters({
          mimeType: "audio/opus",
          clockRate: 48000,
          channels: 2,
          parameters: "minptime=10;useinbandfec=1;stereo=1;sprop-stereo=1",
        }),
      ],
      video: [],
    },
  });

  /** Resolves once `pc`'s description can go out: gathering is complete, or `settle` ms after
   * the first candidate of the type `config` waits for once the description holds one, or
   * after GATHER_MS. With `seenIsEnough` (the relay probe) the candidate's event is enough.
   * Resolves to whether such a candidate came. */
  const gathered = (pc, config, settle = SETTLE_MS, seenIsEnough = false) =>
    new Promise((done) => {
      const want = wantedCandidate(config);
      const inDescription = () =>
        (pc.localDescription?.sdp ?? "")
          .split(/\r?\n/)
          .some((l) => l.startsWith("a=candidate:") && candidateFits(l, want));
      if (pc.iceGatheringState === "complete") return done(inDescription());
      let seen = false;
      let soon = null;
      let settled = false;
      const timer = setTimeout(finish, GATHER_MS);
      const subs = [
        pc.iceGatheringStateChange.subscribe((state) => state === "complete" && finish()),
        pc.onIceCandidate?.subscribe((c) => c && candidateFits(c.candidate, want) && found()),
      ];
      if (inDescription()) found();
      // After the settle time, the first moment the description holds a fitting candidate.
      function check() {
        if (settled && (seenIsEnough || inDescription())) finish();
      }
      function found() {
        seen = true;
        soon ??= setTimeout(() => {
          settled = true;
          check();
        }, settle);
        check();
      }
      function finish() {
        clearTimeout(timer);
        clearTimeout(soon);
        for (const sub of subs) sub?.unSubscribe?.();
        done(seen || inDescription());
      }
    });

  /** Whether a relay candidate can be had with `config` within `ms`: the first one answers. */
  async function probeRelay(config, ms) {
    const relayOnly = { ...settings(config), iceTransportPolicy: "relay" };
    const pc = new RTCPeerConnection(relayOnly);
    try {
      pc.addTransceiver("audio", { direction: "sendrecv" });
      await pc.setLocalDescription(await pc.createOffer());
      return await Promise.race([gathered(pc, relayOnly, 0, true), new Promise((done) => setTimeout(() => done(false), ms))]);
    } catch {
      return false;
    } finally {
      await pc.close().catch?.(() => {});
    }
  }

  class Peers {
    /**
     * `config` is the stay's (ICE servers and policy); `hooks` are the stay's:
     * signal(session, json), seal(session, bytes), open(session, bytes), audio(session,
     * bytes), connected(session), failed(session, text).
     */
    constructor(config, hooks) {
      this.config = settings(config);
      this.hooks = hooks;
      this.links = new Map();
    }

    link(session) {
      let link = this.links.get(session);
      if (link) return link;
      const pc = new RTCPeerConnection(this.config);
      link = { pc, transceiver: null, connected: false, seq: random(SEQ), ts: random(TS), subs: [] };
      this.links.set(session, link);
      link.subs.push(
        pc.onTrack.subscribe((track) => {
          link.subs.push(
            track.onReceiveRtp.subscribe((rtp) => {
              const frame = this.hooks.open(session, new Uint8Array(rtp.payload));
              if (frame) this.hooks.audio(session, frame);
            }),
          );
        }),
        pc.connectionStateChange.subscribe((state) => {
          if (state === "connected" && !link.connected) {
            link.connected = true;
            this.hooks.connected(session);
          } else if (state === "failed") {
            link.connected = false;
            this.hooks.failed(session, "a media connection failed");
          }
        }),
      );
      return link;
    }

    async open(session, offer) {
      const link = this.link(session);
      if (!offer) return;
      try {
        link.transceiver = link.pc.addTransceiver("audio", { direction: "sendrecv" });
        await link.pc.setLocalDescription(await link.pc.createOffer());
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
          link.transceiver = link.pc.getTransceivers().find((t) => t.kind === "audio") ?? null;
          if (link.transceiver) link.transceiver.direction = "sendrecv";
          await link.pc.setLocalDescription(await link.pc.createAnswer());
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

    /** Seals `frame` (one Opus packet of `samples` at 48 kHz) for each connected peer the
     * stay sends to, and sends it; a peer the hooks give nothing for gets nothing. */
    sendFrame(frame, samples) {
      let sent = 0;
      for (const [session, link] of this.links) {
        const sender = link.transceiver?.sender;
        if (!link.connected || !sender) continue;
        const sealed = this.hooks.seal(session, frame);
        if (!sealed) continue;
        const payloadType = sender.codec?.payloadType;
        if (payloadType === undefined) continue;
        const header = new RtpHeader({
          payloadType,
          sequenceNumber: link.seq,
          timestamp: link.ts,
          ssrc: sender.ssrc,
          marker: false,
        });
        link.seq = (link.seq + 1) % SEQ;
        link.ts = (link.ts + samples) % TS;
        sender.sendRtp(new RtpPacket(header, Buffer.from(sealed))).catch(() => {});
        sent += 1;
      }
      return sent;
    }

    close(session) {
      const link = this.links.get(session);
      if (!link) return;
      this.links.delete(session);
      for (const s of link.subs) s.unSubscribe?.();
      link.pc.close().catch?.(() => {});
    }

    setTrack() {
      throw new Error("Node.js has no media tracks: send Opus frames with sendAudio or play");
    }

    /** The channel's bitrate: nothing here encodes (the application's Opus packets go out as
     * they are), so it is the application's to follow (`voice.bitrate`). */
    setBitrate(bitrate) {
      this.bitrate = bitrate;
    }

    closeAll() {
      for (const session of [...this.links.keys()]) this.close(session);
    }
  }

  return { probeRelay, Peers };
}

function random(below) {
  return Math.floor(Math.random() * below);
}
