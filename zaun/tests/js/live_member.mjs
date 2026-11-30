// The Node half of tests/live_js.rs: a member over the WebAssembly build, against a real host
// and a local relay, steered by the Rust test through stdin and stdout. Not run on its own.
import fs from "node:fs";
import readline from "node:readline";
import { Client } from "zaun-client";

const env = (k) => {
  const v = process.env[k];
  if (!v) throw new Error(`${k} is not set`);
  return v;
};
const smp = env("ZAUN_LIVE_SMP");
const xftp = env("ZAUN_LIVE_XFTP");
for (const r of [smp, xftp]) {
  if (!/@127\.0\.0\.1:\d+$/.test(r)) throw new Error("live tests only use local servers");
}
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

const start = (more) =>
  Client.start({ name: "Node", key, relays: [smp, xftp], commandTimeout: 30000, ...more });

// Join, post, hear the owner's reply.
let client = await start({});
// Saving from inside a `change` handler, which can run in the middle of the client's own work.
let saves = 0;
client.on("change", () => {
  client.save();
  saves += 1;
});
const ready = event(client, "ready", () => true, 60000, "ready");
const community = await client.join(link, "Node member");
await ready;
if (saves === 0) throw new Error("no change event while joining");
say(`joined ${community}`);
const snapshot = client.save();

const sent = await client.sendMessage(community, channel, "hello from node");
say(`sent ${sent.message_id}`);
const reply = await event(client, "message", (m) => m.reply_to === sent.message_id, 30000, "the reply");
say(`reply ${reply.content}`);
if (reply.author !== owner) throw new Error("the reply is not the owner's");

// Attachments both ways: Node uploads and posts one, then downloads the owner's.
const note = new TextEncoder().encode("a file from node");
const uploaded = await client.upload(community, channel, note, "note.txt");
const posted = await client.sendWithAttachments(community, channel, "with a file", [uploaded]);
say(`attached ${posted.message_id}`);
const theirs = await event(client, "message", (m) => m.attachments.length > 0 && m.author === owner, 60000, "the owner's file");
const got = await client.download(community, channel, theirs.attachments[0]);
say(`downloaded ${got.name} ${new TextDecoder().decode(got.bytes)}`);
const tampered = { ...theirs.attachments[0], size: theirs.attachments[0].size + 1 };
try {
  await client.download(community, channel, tampered);
  throw new Error("a download that does not match resolved");
} catch (e) {
  say(`mismatch ${e.code}`);
}

// The cache and a refusal with the host's code.
const members = await client.fetchMembers(community);
say(`members ${members}`);
const c = client.community(community);
if (!c.channels[channel] || c.is_owner) throw new Error("the cache is wrong");
try {
  await client.kick(community, owner, "no");
  throw new Error("a member kicked the owner");
} catch (e) {
  say(`refused ${e.code} ${e.command}`);
}

// A restart from the snapshot and what changed since: ready again, without a new join.
const changes = client.saveChanges();
client.close();
fs.writeFileSync(`${dir}/node.snapshot`, snapshot);
client = await start({ snapshot: fs.readFileSync(`${dir}/node.snapshot`), changes: [changes], commandTimeout: 3000 });
say(`saved ${client.saved().join(",")}`);
await event(client, "ready", (r) => r.community === community, 60000, "ready after the restart");
say(`restored ${client.communities().join(",")}`);
const back = await client.sendMessage(community, channel, "back from node");
say(`sent ${back.message_id}`);

// With the host gone, a command times out.
await hear("host stopped");
try {
  await client.sendMessage(community, channel, "into the void");
  throw new Error("a send without a host resolved");
} catch (e) {
  say(`late ${e.code}`);
}
client.close();
process.exit(0);
