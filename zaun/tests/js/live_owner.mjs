// The Node half of tests/live_js.rs's owner test: Node creates the community on a real host,
// sets it up, invites a native member and talks with it, then restarts from its own saves.
// Steered by the Rust test through stdin and stdout. Not run on its own.
import fs from "node:fs";
import { ZaunClient } from "zaun-client";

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
const start = (more) => ZaunClient.start({ name: "Node owner", key, relays: [smp], ...more });
const keep = (zaun) => zaun.on("change", () => fs.writeFileSync(file, zaun.save()));

let zaun = await start({});
keep(zaun);
const ready = event(zaun, "ready", () => true, 60000, "ready");
const community = await zaun.createCommunity(hostAddress, hostKey, "JS owned", "Node owner");
await ready;
if (!zaun.community(community).is_owner) throw new Error("not the owner");
say(`created ${community}`);

const lounge = await zaun.createChannel(community, "lounge", "text", null);
say(`channel ${lounge.channel_id}`);
const role = await zaun.createRole(community, "helpers", "0");
say(`role ${role.name}`);
const link = await zaun.createInvite(community, 1, 3600);
say(`invite ${link}`); // read by the Rust test, which never prints it

const hi = await event(zaun, "message", (m) => m.content === "hi owner", 60000, "the member's post");
await zaun.reply(community, hi.channel, hi.id, "hi member");
say("replied");

zaun.close();
zaun = await start({ snapshot: fs.readFileSync(file) });
keep(zaun);
say(`saved ${zaun.saved().join(",")}`);
await event(zaun, "ready", (r) => r.community === community, 60000, "ready after the restart");
if (!zaun.community(community).is_owner) throw new Error("not the owner after the restart");
const back = await zaun.sendMessage(community, lounge.channel_id, "owner back");
say(`sent ${back.message_id}`);
zaun.close();
process.exit(0);
