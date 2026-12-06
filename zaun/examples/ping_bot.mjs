// A ping bot over the JS build: joins with an invitation once, answers `!ping`, and keeps
// its state in one sealed file between runs. Build the package first
// (scripts/build-zaun-js.sh).
//
//   ZAUN_KEY='store passphrase' ZAUN_INVITE='zaun://join/…' node examples/ping_bot.mjs
import fs from "node:fs";
import { Client } from "zaun-client";

const file = "ping-bot.snapshot";
const key = process.env.ZAUN_KEY;
if (!key) throw new Error("set ZAUN_KEY to the store passphrase");
const snapshot = fs.existsSync(file) ? fs.readFileSync(file) : undefined;
// `relays: ["smp://…"]` picks the SimpleX servers; without it the official ones are used.
// It reads every channel, so the host pushes them all in full, not only the viewed one.
const client = await Client.start({ name: "Ping bot", key, snapshot, allChannels: true });

client.on("change", () => fs.writeFileSync(file, client.save())); // keep the store
client.on("ready", (community) => console.log(`ready in ${community.name}`));
client.on("messageCreate", async (message) => {
  if (message.mine) return;
  if (message.content === "!ping") await message.reply("pong");
  if (message.content === "!who") {
    await message.channel.send(`${message.author.displayName}, you are in ${message.community.name}`);
  }
});

if (client.saved.size === 0 && process.env.ZAUN_INVITE) {
  await client.join(process.env.ZAUN_INVITE, "Ping bot"); // the link is a secret: never log it
}
