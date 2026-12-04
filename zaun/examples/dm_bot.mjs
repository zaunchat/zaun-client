// A bot over the JS build that DMs every new member and echoes their replies in the DM.
// Build the package first (scripts/build-zaun-js.sh).
//
//   ZAUN_KEY='store passphrase' ZAUN_INVITE='zaun://join/…' node examples/dm_bot.mjs
import fs from "node:fs";
import { Client } from "zaun-client";

const file = "dm-bot.snapshot";
const key = process.env.ZAUN_KEY;
if (!key) throw new Error("set ZAUN_KEY to the store passphrase");
const snapshot = fs.existsSync(file) ? fs.readFileSync(file) : undefined;
const client = await Client.start({ name: "Welcome bot", key, snapshot });

client.on("change", () => fs.writeFileSync(file, client.save()));
client.on("memberAdd", async (member) => {
  if (member.isMe) return;
  try {
    await member.send(`Welcome to ${member.community.name}! Reply here and I will echo it.`);
  } catch (e) {
    console.error(`could not DM ${member}: ${e.message}`); // dms_closed, or rate limited
  }
});
client.on("dmCreate", (channel, recipient) => console.log(`DM open with ${recipient}`));
client.on("messageCreate", async (message) => {
  if (message.mine || !message.channel.isDM) return;
  await message.reply(`you said: ${message.content}`);
});

if (client.saved.size === 0 && process.env.ZAUN_INVITE) {
  await client.join(process.env.ZAUN_INVITE, "Welcome bot");
}
