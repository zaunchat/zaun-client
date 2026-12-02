// The voice transport for Node.js and Bun, which have no WebRTC of their own: werift, a
// WebRTC stack in JavaScript (an optional peer dependency, `npm install werift`). It offers
// what the browser transport in voice.js offers the stay (probeRelay and Peers), with Opus
// frames in and out instead of tracks: every frame is sealed in WebAssembly before it goes in
// an RTP packet, and every packet that arrives is opened there before the application sees
// it. Signalling, keys and policy are the stay's. Media is relayed only, as in the browser,
// unless the host and the application both allow a direct path.

/** How long ICE gathering may take before the description goes out as it is. */
const GATHER_MS = 8000;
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

  const gathered = (pc) =>
    new Promise((done) => {
      if (pc.iceGatheringState === "complete") return done();
      const timer = setTimeout(finish, GATHER_MS);
      const sub = pc.iceGatheringStateChange.subscribe((state) => state === "complete" && finish());
      function finish() {
        clearTimeout(timer);
        sub.unSubscribe?.();
        done();
      }
    });

  /** Whether a relay candidate can be had with `config` within `ms`. */
  async function probeRelay(config, ms) {
    const pc = new RTCPeerConnection({ ...settings(config), iceTransportPolicy: "relay" });
    try {
      pc.addTransceiver("audio", { direction: "sendrecv" });
      await pc.setLocalDescription(await pc.createOffer());
      await Promise.race([gathered(pc), new Promise((done) => setTimeout(done, ms))]);
      return / typ relay /.test(pc.localDescription?.sdp ?? "");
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
          link.transceiver = link.pc.getTransceivers().find((t) => t.kind === "audio") ?? null;
          if (link.transceiver) link.transceiver.direction = "sendrecv";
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

    closeAll() {
      for (const session of [...this.links.keys()]) this.close(session);
    }
  }

  return { probeRelay, Peers };
}

function random(below) {
  return Math.floor(Math.random() * below);
}
