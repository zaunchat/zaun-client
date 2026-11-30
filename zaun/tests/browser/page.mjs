// The browser half of the live tests: steps the driver starts with `run(name, config)`; each
// `say` line goes back to the Rust test through the console.
import init, { Client } from "/pkg/web/zaun_client.js";

const say = (line) => console.log(`say: ${line}`);
const within = (p, ms, what) =>
  Promise.race([p, new Promise((_, no) => setTimeout(() => no(new Error(`no ${what} in ${ms} ms`)), ms))]);
const event = (client, name, test, ms, what) =>
  within(
    new Promise((resolve) => {
      const f = (v) => {
        if (!test(v)) return;
        client.off(name, f);
        resolve(v);
      };
      client.on(name, f);
    }),
    ms,
    what,
  );

// Lines the test sends after the start, in order.
const heard = [];
let wake = () => {};
window.hear = (line) => {
  heard.push(line);
  wake();
};
const hear = async (want) => {
  while (heard.length === 0) await new Promise((ok) => (wake = ok));
  const line = heard.shift();
  if (line !== want) throw new Error(`expected ${want}, got ${line}`);
};
const until = async (test, ms, what) => {
  const end = Date.now() + ms;
  while (!test()) {
    if (Date.now() > end) throw new Error(`no ${what} in ${ms} ms`);
    await new Promise((ok) => setTimeout(ok, 50));
  }
};

const steps = {
  // A member in a voice channel with native members: a tone goes out sealed, their frames
  // come in and open, through the TURN relay only.
  async voice({ tunnel, smp, link, lounge }) {
    const client = await Client.start({ name: "Browser", key: "zaun-client-live-test-only", tunnel, relays: [smp] });
    const ready = event(client, "ready", () => true, 60000, "ready");
    const community = await client.join(link, "Browser member");
    await ready;
    say(`me ${client.community(community).me}`);
    const ctx = new AudioContext();
    const tone = ctx.createOscillator();
    const out = ctx.createMediaStreamDestination();
    tone.connect(out);
    tone.start();
    const voice = await client.joinVoice(community, lounge, { track: out.stream.getAudioTracks()[0] });
    const connected = new Set();
    voice.on("connected", ({ member }) => connected.add(member));
    voice.on("track", ({ stream }) => {
      const a = new Audio();
      a.srcObject = stream;
      a.play().catch(() => {});
    });
    voice.on("warning", ({ detail }) => console.log(`voice warning: ${detail}`));
    say("in voice");

    await hear("owner");
    await until(() => connected.size >= 1 && voice.stats().received > 25 && voice.stats().sent > 25, 30000, "media with the owner");
    say(`flowing ${connected.size}`);

    await hear("second");
    const before = voice.stats().received;
    await until(() => connected.size >= 2 && voice.stats().received > before + 50, 30000, "media with the second member");
    say(`flowing ${connected.size}`);

    await hear("mute");
    await voice.setSelf(true, null);
    say(`muted ${voice.canSend}`);
    await hear("unmute");
    await voice.setSelf(false, null);
    say(`unmuted ${voice.canSend}`);

    await hear("leave");
    const { refused } = voice.stats();
    await voice.leave();
    say(`left refused ${refused}`);

    await hear("rejoin");
    const again = await client.joinVoice(community, lounge, { track: out.stream.getAudioTracks()[0] });
    await until(() => again.stats().received > 25, 30000, "media after rejoining");
    say("flowing again");

    // Closing the client, not the stay: the stay must end with it.
    await hear("close");
    const closing = client.close();
    say("closed"); // the stay ended already; the host hears of it before this resolves
    await closing;
  },

  // A host whose TURN relay refuses the credential: the join fails and says nothing of it.
  async refused({ tunnel, smp, link, lounge }) {
    const client = await Client.start({ name: "Browser", key: "zaun-client-live-test-only", tunnel, relays: [smp] });
    const ready = event(client, "ready", () => true, 60000, "ready");
    const community = await client.join(link, "Browser member");
    await ready;
    say(`me ${client.community(community).me}`);
    try {
      await client.joinVoice(community, lounge, {});
      say("joined anyway");
    } catch (e) {
      say(`refused ${e.code} ${e.detail}`);
    }
    client.close();
  },

  // What this browser's WebRTC does here: a relay candidate from the TURN server, the size of
  // an audio offer, and which encoded-transform API it has.
  async ice({ turn }) {
    say(`transform script=${typeof RTCRtpScriptTransform} streams=${typeof RTCRtpSender.prototype.createEncodedStreams}`);
    const pc = new RTCPeerConnection({ iceServers: [turn], iceTransportPolicy: "relay" });
    pc.addTransceiver("audio", { direction: "sendrecv" });
    const gathered = new Promise((ok) => {
      pc.onicegatheringstatechange = () => pc.iceGatheringState === "complete" && ok();
    });
    await pc.setLocalDescription(await pc.createOffer());
    await within(gathered, 10000, "ICE gathering");
    const sdp = pc.localDescription.sdp;
    const kinds = [...sdp.matchAll(/a=candidate:\S+ \d+ \S+ \d+ \S+ \d+ typ (\w+)/g)].map((m) => m[1]);
    say(`candidates ${kinds.join(",") || "none"}`);
    say(`offer bytes ${new TextEncoder().encode(JSON.stringify({ t: "offer", sdp })).length}`);
    pc.close();
  },
  async member({ tunnel, smp, link, channel, owner }) {
    const client = await Client.start({ name: "Browser", key: "zaun-client-live-test-only", tunnel, relays: [smp] });
    const ready = event(client, "ready", () => true, 60000, "ready");
    const community = await client.join(link, "Browser member");
    await ready;
    say(`joined ${community}`);
    const sent = await client.sendMessage(community, channel, "hello from the browser");
    say(`sent ${sent.message_id}`);
    const reply = await event(client, "message", (m) => m.reply_to === sent.message_id, 30000, "the reply");
    if (reply.author !== owner) throw new Error("the reply is not the owner's");
    say(`reply ${reply.content}`);
    client.close();
  },
};

window.run = async (name, config) => {
  await init();
  try {
    await steps[name](config);
    say("done");
  } catch (e) {
    say(`failed ${e?.code ?? ""} ${e?.message ?? e?.detail ?? JSON.stringify(e)}`);
  }
};
window.ready = true;
