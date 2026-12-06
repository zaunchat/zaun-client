// The Node half of `a_browser_a_node_member_and_a_native_member_hear_each_other` (tests/
// live_browser.rs): a member in a voice channel over werift, relayed only, with a browser and
// a native member. It sends numbered frames unless told to be quiet, and reports whom it heard.
// Not run on its own; needs werift installed.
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
const native = env("ZAUN_LIVE_NATIVE"); // the native member's id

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

const frame = (text) => new Uint8Array([0xfc, ...new TextEncoder().encode(text)]);

try {
  const client = await Client.start({ allChannels: true, name: "Node", key: "zaun-client-live-test-only", relays: [smp], commandTimeout: 30000 });
  const community = await client.join(link, "Node member");
  say(`me ${community.me.id}`);
  const voice = await community.channel(lounge).join({ consent: "direct" });
  const heard = new Map();
  let wrong = 0;
  voice.on("audio", ({ member, frame: f }) => {
    // The native member's frames open to what it sent; the browser's are its encoder's.
    if (member.id === native && !new TextDecoder().decode(f).startsWith("native frame")) wrong += 1;
    heard.set(member.id, (heard.get(member.id) ?? 0) + 1);
  });
  voice.on("warning", ({ detail }) => process.stderr.write(`voice warning: ${detail}\n`));
  say("in voice");

  // Numbered frames every 20 ms while speaking.
  let n = 0;
  let speaking = true;
  const speak = async () => {
    while (speaking) {
      n += 1;
      voice.sendAudio(frame(`node frame ${n}`));
      await new Promise((ok) => setTimeout(ok, 20));
    }
  };
  let sender = speak();

  await hear("heard");
  await until(
    () => heard.size >= 2 && [...heard.values()].every((c) => c > 25),
    30000,
    () => `frames from both (${JSON.stringify([...heard])})`,
  );
  say(`heard ${[...heard.keys()].sort().join(",")} wrong ${wrong}`);

  await hear("quiet");
  speaking = false;
  await sender;
  say("quiet");
  await hear("speak");
  speaking = true;
  sender = speak();
  say("speaking");

  await hear("leave");
  speaking = false;
  await sender;
  const { refused } = voice.stats();
  await voice.disconnect();
  say(`left refused ${refused} wrong ${wrong}`);
  await client.close();
  say("done");
  input.close();
  process.stdin.destroy();
} catch (e) {
  say(`failed ${e?.code ?? ""} ${e?.message ?? e?.detail ?? JSON.stringify(e)}`);
  process.exit(1);
}
