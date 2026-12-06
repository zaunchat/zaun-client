// The Node half of `a_node_member_talks_in_voice_through_the_turn_relay_only` (tests/live_js.rs):
// a member in a voice channel over werift, relayed only. It sends numbered Opus packets and
// reports the native members' frames it opened. Not run on its own; needs werift installed.
import readline from "node:readline";
import { Client } from "zaun-client";

const env = (k) => {
  const v = process.env[k];
  if (!v) throw new Error(`${k} is not set`);
  return v;
};
const smp = env("ZAUN_LIVE_SMP");
if (!/@127\.0\.0\.1:\d+$/.test(smp)) throw new Error("live tests only use local servers");
const link = env("ZAUN_LIVE_LINK"); // a secret: never printed
const lounge = env("ZAUN_LIVE_LOUNGE");

const say = (line) => process.stdout.write(`${line}\n`);
const input = readline.createInterface({ input: process.stdin });
const lines = input[Symbol.asyncIterator]();
const hear = async (want) => {
  const { value } = await lines.next();
  if (value !== want) throw new Error(`expected ${want}, got ${value}`);
};
const until = async (test, ms, what) => {
  const end = Date.now() + ms;
  while (!test()) {
    if (Date.now() > end) throw new Error(`no ${typeof what === "function" ? what() : what} in ${ms} ms`);
    await new Promise((ok) => setTimeout(ok, 20));
  }
};

// An Opus TOC byte (CELT, fullband, 20 ms, one frame) and then text: any bytes go end to end.
const TOC = 0xfc;
const frame = (text) => new Uint8Array([TOC, ...new TextEncoder().encode(text)]);
const text = (f) => new TextDecoder().decode(f.subarray(1));

try {
  const client = await Client.start({ allChannels: true, name: "Node", key: "zaun-client-live-test-only", relays: [smp], commandTimeout: 30000 });
  const community = await client.join(link, "Node member");
  say(`me ${community.me.id}`);
  const voice = await community.channel(lounge).join({ consent: "direct" });
  const heard = new Map();
  voice.on("audio", ({ member, frame: f }) => {
    if (!text(f).startsWith("native frame")) throw new Error("a frame did not open to what was sent");
    heard.set(member.id, (heard.get(member.id) ?? 0) + 1);
  });
  voice.on("warning", ({ detail }) => process.stderr.write(`voice warning: ${detail}\n`));
  say("in voice");

  // Numbered frames every 20 ms until told to stop.
  let n = 0;
  let sending = true;
  const sender = (async () => {
    while (sending) {
      n += 1;
      voice.sendAudio(frame(`node frame ${n}`));
      await new Promise((ok) => setTimeout(ok, 20));
    }
  })();

  await hear("owner");
  await until(() => (heard.size >= 1 && [...heard.values()][0] > 25), 30000, () => `frames from the owner (${JSON.stringify(voice.stats())})`);
  say(`heard ${heard.size}`);

  // A member who joins after Node offers, and Node answers.
  await hear("second");
  await until(
    () => heard.size >= 2 && [...heard.values()].every((n) => n > 25),
    30000,
    () => `frames from the second member (${JSON.stringify([...heard.values()])})`,
  );
  say(`heard ${heard.size}`);

  await hear("mute");
  await voice.mute();
  say(`muted ${voice.canSend}`);
  await hear("unmute");
  await voice.unmute();
  say(`unmuted ${voice.canSend}`);

  await hear("leave");
  sending = false;
  await sender;
  const { refused } = voice.stats();
  await voice.disconnect();
  say(`left refused ${refused}`);
  await client.close();
  say("done");
  // Nothing else may keep Node running now: the test waits for it to exit by itself.
  input.close();
  process.stdin.destroy();
} catch (e) {
  say(`failed ${e?.code ?? ""} ${e?.message ?? e?.detail ?? JSON.stringify(e)}`);
  process.exit(1);
}
