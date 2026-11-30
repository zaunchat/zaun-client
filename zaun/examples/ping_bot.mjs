// A ping bot over the JS build: joins with an invitation, answers `!ping`, and keeps its
// state in one sealed file between runs. Build the package first (scripts/build-zaun-js.sh).
//
//   ZAUN_KEY='store passphrase' ZAUN_INVITE='zaun://join/…' node examples/ping_bot.mjs
import fs from "node:fs";
import { Client } from "zaun-client";

const file = "ping-bot.snapshot";
const key = process.env.ZAUN_KEY;
if (!key) throw new Error("set ZAUN_KEY to the store passphrase");
const snapshot = fs.existsSync(file) ? fs.readFileSync(file) : undefined;
// `relays: ["smp://…"]` picks the SimpleX servers; without it the official ones are used.
const client = await Client.start({ name: "Ping bot", key, snapshot });

// The store changed (a new community, cursors moving on): keep it.
client.on("change", () => fs.writeFileSync(file, client.save()));
client.on("ready", ({ community }) => console.log("ready in", community));
client.on("message", async (m) => {
  if (m.content === "!ping") await client.reply(m.community, m.channel, m.id, "pong");
});

if (client.saved().length === 0 && process.env.ZAUN_INVITE) {
  await client.join(process.env.ZAUN_INVITE, "Ping bot"); // the link is a secret: never log it
}
