// The Node half of tests/live_js.rs's owner test: Node creates the community on a real host,
// sets it up, invites a native member and talks with it, then restarts from its own saves.
// Steered by the Rust test through stdin and stdout. Not run on its own.
import fs from "node:fs";
import { Client } from "zaun-client";

const env = (k) => {
  const v = process.env[k];
  if (!v) throw new Error(`${k} is not set`);
  return v;
};
const smp = env("ZAUN_LIVE_SMP");
if (!/@127\.0\.0\.1:\d+$/.test(smp)) throw new Error("live tests only use a local relay");
const hostAddress = env("ZAUN_LIVE_HOST_ADDRESS");
const hostKey = env("ZAUN_LIVE_HOST_KEY");
const file = `${env("ZAUN_LIVE_DIR")}/owner.snapshot`;
const key = "zaun-client-live-test-only";

const say = (line) => process.stdout.write(`${line}\n`);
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
const start = (more) => Client.start({ name: "Node owner", key, relays: [smp], ...more });
const keep = (client) => client.on("change", () => fs.writeFileSync(file, client.save()));

let client = await start({});
keep(client);
const ready = event(client, "ready", () => true, 60000, "ready");
const community = await client.createCommunity(hostAddress, hostKey, "JS owned", "Node owner");
await ready;
if (!client.community(community).is_owner) throw new Error("not the owner");
say(`created ${community}`);

const lounge = await client.createChannel(community, "lounge", "text", null);
say(`channel ${lounge.channel_id}`);
const role = await client.createRole(community, "helpers", "0");
say(`role ${role.name}`);
const link = await client.createInvite(community, 1, 3600);
say(`invite ${link}`); // read by the Rust test, which never prints it

const hi = await event(client, "message", (m) => m.content === "hi owner", 60000, "the member's post");
await client.reply(community, hi.channel, hi.id, "hi member");
say("replied");

client.close();
client = await start({ snapshot: fs.readFileSync(file) });
keep(client);
say(`saved ${client.saved().join(",")}`);
await event(client, "ready", (r) => r.community === community, 60000, "ready after the restart");
if (!client.community(community).is_owner) throw new Error("not the owner after the restart");
const back = await client.sendMessage(community, lounge.channel_id, "owner back");
say(`sent ${back.message_id}`);
client.close();
process.exit(0);
