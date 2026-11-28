// The Node half of tests/live_js.rs: a member over the WebAssembly build, against a real host
// and a local relay, steered by the Rust test through stdin and stdout. Not run on its own.
import fs from "node:fs";
import readline from "node:readline";
import { ZaunClient } from "zaun-client";

const env = (k) => {
  const v = process.env[k];
  if (!v) throw new Error(`${k} is not set`);
  return v;
};
const smp = env("ZAUN_LIVE_SMP");
if (!/@127\.0\.0\.1:\d+$/.test(smp)) throw new Error("live tests only use a local relay");
const link = env("ZAUN_LIVE_LINK"); // a secret: never printed
const channel = env("ZAUN_LIVE_CHANNEL");
const owner = env("ZAUN_LIVE_OWNER");
const dir = env("ZAUN_LIVE_DIR");
const key = "zaun-client-live-test-only";

const say = (line) => process.stdout.write(`${line}\n`);
const lines = readline.createInterface({ input: process.stdin })[Symbol.asyncIterator]();
const hear = async (want) => {
  const { value } = await lines.next();
  if (value !== want) throw new Error(`expected ${want}, got ${value}`);
};
const within = (p, ms, what) =>
  Promise.race([p, new Promise((_, no) => setTimeout(() => no(new Error(`no ${what} in ${ms} ms`)), ms))]);
const event = (zaun, name, test, ms, what) =>
  within(
    new Promise((resolve) => {
      const f = (v) => {
        if (!test(v)) return;
        zaun.off(name, f);
        resolve(v);
      };
      zaun.on(name, f);
    }),
    ms,
    what,
  );

const start = (more) => ZaunClient.start({ name: "Node", key, relays: [smp], commandTimeout: 30000, ...more });

// Join, post, hear the owner's reply.
let zaun = await start({});
// Saving from inside a `change` handler, which can run in the middle of the client's own work.
let saves = 0;
zaun.on("change", () => {
  zaun.save();
  saves += 1;
});
const ready = event(zaun, "ready", () => true, 60000, "ready");
const community = await zaun.join(link, "Node member");
await ready;
if (saves === 0) throw new Error("no change event while joining");
say(`joined ${community}`);
const snapshot = zaun.save();

const sent = await zaun.sendMessage(community, channel, "hello from node");
say(`sent ${sent.message_id}`);
const reply = await event(zaun, "message", (m) => m.reply_to === sent.message_id, 30000, "the reply");
say(`reply ${reply.content}`);
if (reply.author !== owner) throw new Error("the reply is not the owner's");

// The cache and a refusal with the host's code.
const members = await zaun.fetchMembers(community);
say(`members ${members}`);
const c = zaun.community(community);
if (!c.channels[channel] || c.is_owner) throw new Error("the cache is wrong");
try {
  await zaun.kick(community, owner, "no");
  throw new Error("a member kicked the owner");
} catch (e) {
  say(`refused ${e.code} ${e.command}`);
}

// A restart from the snapshot and what changed since: ready again, without a new join.
const changes = zaun.saveChanges();
zaun.close();
fs.writeFileSync(`${dir}/node.snapshot`, snapshot);
zaun = await start({ snapshot: fs.readFileSync(`${dir}/node.snapshot`), changes: [changes], commandTimeout: 3000 });
say(`saved ${zaun.saved().join(",")}`);
await event(zaun, "ready", (r) => r.community === community, 60000, "ready after the restart");
say(`restored ${zaun.communities().join(",")}`);
const back = await zaun.sendMessage(community, channel, "back from node");
say(`sent ${back.message_id}`);

// With the host gone, a command times out.
await hear("host stopped");
try {
  await zaun.sendMessage(community, channel, "into the void");
  throw new Error("a send without a host resolved");
} catch (e) {
  say(`late ${e.code}`);
}
zaun.close();
process.exit(0);
