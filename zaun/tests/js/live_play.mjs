// The Node half of `a_node_member_plays_an_ogg_opus_file_and_a_native_member_hears_every_packet`
// (tests/live_js.rs): a member in a voice channel over werift, relayed only, that sends marker
// frames until told to play, then plays an Ogg Opus file with `play(path)`. Not run on its own;
// needs werift installed.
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
const file = env("ZAUN_LIVE_OPUS");

const say = (line) => process.stdout.write(`${line}\n`);
const input = readline.createInterface({ input: process.stdin });
const lines = input[Symbol.asyncIterator]();
const hear = async (want) => {
  const { value } = await lines.next();
  if (value !== want) throw new Error(`expected ${want}, got ${value}`);
};

// A marker frame: an Opus TOC byte and text the native side tells from the file's packets.
const marker = (n) => new Uint8Array([0xfc, ...new TextEncoder().encode(`zaun marker ${n}`)]);

try {
  const client = await Client.start({ allChannels: true, name: "Node", key: "zaun-client-live-test-only", relays: [smp], commandTimeout: 30000 });
  const community = await client.join(link, "Node player");
  say(`me ${community.me.id}`);
  const voice = await community.channel(lounge).join({ consent: "direct" });
  voice.on("warning", ({ detail }) => process.stderr.write(`voice warning: ${detail}\n`));
  say("in voice");

  // Markers every 20 ms until the native member has opened some: then the keys and the
  // connection are in place, and every packet of the file can go out.
  let n = 0;
  let marking = true;
  const markers = (async () => {
    while (marking) {
      n += 1;
      voice.sendAudio(marker(n));
      await new Promise((ok) => setTimeout(ok, 20));
    }
  })();
  await hear("play");
  marking = false;
  await markers;

  const before = voice.stats().sent;
  const playing = voice.play(file);
  await playing.finished;
  say(`played ${voice.stats().sent - before}`);

  await hear("leave");
  const { refused } = voice.stats();
  await voice.disconnect();
  say(`left refused ${refused}`);
  await client.close();
  say("done");
  input.close();
  process.stdin.destroy();
} catch (e) {
  say(`failed ${e?.code ?? ""} ${e?.message ?? e?.detail ?? JSON.stringify(e)}`);
  process.exit(1);
}
