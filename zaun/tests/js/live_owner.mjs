// The Node half of tests/live_js.rs's owner test: Node creates the community on a real host,
// sets it up, invites a native member and talks with it, then restarts from its own saves.
// Steered by the Rust test through stdin and stdout. Not run on its own.
import fs from "node:fs";
import { Client, Permissions } from "zaun-client";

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
const start = (more) => Client.start({ allChannels: true, name: "Node owner", key, relays: [smp], ...more });
const keep = (client) => client.on("change", () => fs.writeFileSync(file, client.save()));

let client = await start({});
keep(client);
const community = await client.createCommunity({ host: hostAddress, hostKey, name: "JS owned", displayName: "Node owner" });
if (!community.isOwner || community.name !== "JS owned") throw new Error("not the owner, or not named");
say(`created ${community.id}`);

const created = event(client, "channelCreate", (c) => c.name === "lounge", 30000, "channelCreate");
const lounge = await community.channels.create("lounge");
if ((await created).id !== lounge.id || !lounge.isText()) throw new Error("channelCreate named another channel");
say(`channel ${lounge.id}`);
const roleMade = event(client, "roleCreate", (r) => r.name === "helpers", 30000, "roleCreate");
const role = await community.roles.create("helpers", { permissions: Permissions.Flags.KickMembers });
const seen = await roleMade;
if (seen.id !== role.id || !seen.permissions.has(Permissions.Flags.KickMembers)) throw new Error("roleCreate is wrong");
say(`role ${role.name}`);
const link = await community.createInvite({ maxUses: 1, expiresIn: 3600 });
say(`invite ${link}`); // read by the Rust test, which never prints it

const hi = await event(client, "messageCreate", (m) => m.content === "hi owner", 60000, "the member's post");
await hi.reply("hi member");
say("replied");

await client.close();
client = await start({ snapshot: fs.readFileSync(file) });
keep(client);
say(`saved ${[...client.saved.keys()].join(",")}`);
await event(client, "ready", (c) => c.id === community.id, 60000, "ready after the restart");
if (!client.community(community.id).isOwner) throw new Error("not the owner after the restart");
const back = await client.community(community.id).channel(lounge.id).send("owner back");
say(`sent ${back.id}`);
await client.close();
process.exit(0);
