// The Node build with no relay reachable: it starts, refuses bad calls with their codes,
// saves Zaun's rows with the SimpleX store and starts again from them. Run
// `scripts/build-zaun-js.sh`, then `node --test zaun/tests/js/*.test.mjs` (or `bun test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import { Client, EmbedBuilder, Permissions, SimplexClient, ZaunError, voiceConsentText } from "zaun-client";

// A relay address on a local port that nothing listens on: every connect is refused.
async function deadRelay() {
  const server = net.createServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  return `smp://jZxOZYTgS4Q3Mp5r4wJW5ruxuQAPb8y5pa4a1DI2l6Y=@127.0.0.1:${port}`;
}

const COMMUNITY = "A".repeat(43); // a well-formed community id no client belongs to
const CHANNEL = "A".repeat(22);
const code = (c) => (e) => e instanceof ZaunError && e.code === c;

test("a client with no relay reachable refuses bad calls and saves cleanly", async () => {
  const client = await Client.start({
    name: "Node bot",
    key: "node-key",
    relays: [await deadRelay()],
    commandTimeout: 1500,
  });
  assert.ok(client.simplex instanceof SimplexClient, "the SimpleX client underneath");
  assert.equal(client.simplex.user?.name, "Node bot", "start resolves once the store is loaded");
  assert.equal(client.communities.size, 0);
  assert.equal(client.saved.size, 0);
  const stranger = client.community(COMMUNITY);
  assert.equal(stranger.name, "");
  assert.equal(stranger.channels.size, 0);
  assert.throws(() => client.community("nope").name, (e) => e.code === "bad_argument");

  await assert.rejects(client.join("https://example.com", "Bot"), code("bad_link"));
  await assert.rejects(stranger.channel(CHANNEL).send("hi"), code("unknown_community"));
  await assert.rejects(stranger.member(CHANNEL).kick(), (e) => e instanceof ZaunError);
  await assert.rejects(client.raw.command(COMMUNITY, null, "no.such", {}), (e) => e.code === "protocol");
  await assert.rejects(client.raw.command(COMMUNITY, null, "session.hello", {}), (e) => e.code === "protocol");
  await assert.rejects(
    client.raw.command(COMMUNITY, null, "channel.create", { kind: "text" }),
    (e) => e.code === "protocol" && /channel\.create/.test(e.detail),
    "a body that does not fit its command is refused before it is sent",
  );
  await assert.rejects(stranger.channel(CHANNEL).join(), code("voice"), "not a voice channel");
  // The outbox: nothing on its way, a post for a community this client is not in is refused at
  // once, and only a failed post can be retried or discarded.
  assert.deepEqual(client.outbox(), []);
  // Rate limits: none in force, for every community or one; a bad id is refused.
  assert.deepEqual(client.rateLimits(), []);
  assert.deepEqual(client.rateLimits(stranger), []);
  assert.throws(() => client.raw.rateLimits("nope"), (e) => e.code === "bad_argument");
  assert.throws(() => stranger.channel(CHANNEL).sendPending("hi"), code("unknown_community"));
  assert.throws(
    () => client.raw.sendPending(COMMUNITY, CHANNEL, { content: "x", attachments: ["A".repeat(22)] }),
    (e) => e.code === "bad_argument" && /outbox/.test(e.detail),
    "files never go through the outbox",
  );
  const rawCode = (c) => (e) => e.code === c;
  assert.throws(() => client.raw.sendPending(COMMUNITY, CHANNEL, { reply_to: "nope" }), rawCode("bad_argument"));
  assert.throws(() => client.raw.sendPending(COMMUNITY, CHANNEL, { reply_to: "A".repeat(22) }), rawCode("unknown_community"));
  assert.throws(() => client.raw.expressionQuota(COMMUNITY), rawCode("unknown_community"));
  await assert.rejects(client.raw.historyAround(COMMUNITY, CHANNEL, 1.5, 10), rawCode("bad_argument"));
  await assert.rejects(stranger.channel(CHANNEL).historyAround(5, 10), code("unknown_community"));
  await assert.rejects(client.retryPost(5), (e) => e.code === "protocol");
  await assert.rejects(client.discardPost(5), (e) => e.code === "protocol");
  assert.equal(client.linkEmbeds, true);
  assert.throws(() => stranger.prepareAvatarImage(new Uint8Array([1]), "image/png"), code("bad_image"));
  await assert.rejects(stranger.setAvatar(new Blob([new Uint8Array([1])], { type: "image/png" })), code("bad_image"));
  await assert.rejects(stranger.setAvatar(null), code("unknown_community"));
  await assert.rejects(stranger.channel(CHANNEL).pins(), code("unknown_community"));
  await assert.rejects(stranger.automod.list(), code("unknown_community"));
  await assert.rejects(stranger.commandPermissions(CHANNEL), code("unknown_community"));
  await assert.rejects(stranger.botLogs(CHANNEL), code("unknown_community"));
  await assert.rejects(stranger.channel(CHANNEL).bulkDelete([CHANNEL]), code("unknown_community"));
  assert.equal(client.raw.syncStats().messages_out, 0);
  await assert.rejects(
    client.raw.joinVoice(COMMUNITY, CHANNEL, {}),
    (e) => e.code === "unsupported",
    "voice needs a browser's WebRTC",
  );

  // Embeds are checked by the protocol's rules before the community is looked up.
  const raw = (c) => (e) => e.code === c;
  assert.throws(() => client.raw.checkEmbeds(COMMUNITY, [{}]), (e) => e.code === "protocol" && /embeds/.test(e.detail));
  assert.throws(() => client.raw.checkEmbeds(COMMUNITY, [{ title: "t", url: "http://x.org" }]), raw("protocol"));
  assert.throws(() => client.raw.checkEmbeds(COMMUNITY, [{ title: 5 }]), raw("bad_argument"));
  assert.throws(() => client.raw.checkEmbeds(COMMUNITY, [{ title: "t" }]), raw("unknown_community"));
  // The stand-in a picture has before its upload decodes as an attachment id.
  const pictured = [{ title: "t", image: "A".repeat(22), author: { name: "a", icon: "A".repeat(22) } }];
  assert.throws(() => client.raw.checkEmbeds(COMMUNITY, pictured), raw("unknown_community"));
  await assert.rejects(
    stranger.channel(CHANNEL).send({ embeds: [new EmbedBuilder().setTitle("t").setImage({ name: "a.png", data: new Uint8Array([1]) })] }),
    code("unknown_community"),
    "checked with its stand-in, then refused for a community this client is not in",
  );
  client.raw.checkEmbeds(COMMUNITY, []);
  await assert.rejects(stranger.channel(CHANNEL).send({ embeds: [new EmbedBuilder()] }), code("protocol"));
  await assert.rejects(stranger.channel(CHANNEL).send(new EmbedBuilder().setTitle("t")), code("unknown_community"));
  await assert.rejects(
    client.raw.sendMessageWith(COMMUNITY, CHANNEL, { content: "", embeds: [{ title: "t" }] }),
    raw("unknown_community"),
  );

  const mods = new Permissions([Permissions.Flags.KickMembers, Permissions.Flags.BanMembers]);
  assert.ok(mods.has(Permissions.Flags.KickMembers) && !mods.has(Permissions.Flags.ManageRoles));
  assert.deepEqual(mods.toArray(), ["KickMembers", "BanMembers"]);
  assert.ok(new Permissions(Permissions.Flags.Administrator).has(Permissions.Flags.ManageRoles));
  assert.equal(Permissions.Flags.PinMessages, 1n << 29n);
  assert.equal(Permissions.Flags.ManageBots, 1n << 30n);
  // Administrator implies every bit but ManageBots, which only the owner gives (H6).
  const admin = new Permissions(Permissions.Flags.Administrator);
  assert.ok(admin.has(Permissions.Flags.PinMessages));
  assert.ok(!admin.has(Permissions.Flags.ManageBots));
  assert.ok(!admin.has([Permissions.Flags.ManageBots, Permissions.Flags.KickMembers]));
  const both = new Permissions([Permissions.Flags.Administrator, Permissions.Flags.ManageBots]);
  assert.ok(both.has([Permissions.Flags.ManageBots, Permissions.Flags.KickMembers]));
  assert.deepEqual(new Permissions(Permissions.Flags.ManageBots).toArray(), ["ManageBots"]);

  // An owner's keys: none here for a community this client is not in.
  assert.deepEqual(stranger.recoveryStatus(), { held: false, exported_at: null });
  assert.throws(() => stranger.exportRecoveryKey(), raw("protocol"));
  assert.throws(() => stranger.forgetRecoveryKey(), raw("protocol"), "never exported");
  assert.throws(() => stranger.approveExport("short"), raw("protocol"));
  assert.throws(() => stranger.approveExport("A".repeat(43)), raw("protocol"), "no root key");
  await assert.rejects(stranger.recoverRoot(), code("protocol"));
  await assert.rejects(stranger.recoverRoot("zaun-recovery-v1.x"), code("protocol"));
  assert.match(await voiceConsentText("direct"), /everyone in the call/);
  assert.equal(await voiceConsentText("sometimes"), null);
  await assert.rejects(stranger.members.fetchJoinedAfter(0), code("unknown_community"));

  const bytes = client.save();
  assert.ok(bytes instanceof Uint8Array && bytes.length > 0);
  await client.close();
  await assert.rejects(stranger.leave(), code("closed"));

  const again = await Client.start({ key: "node-key", snapshot: bytes, relays: [await deadRelay()] });
  assert.equal(again.simplex.user?.name, "Node bot");
  assert.equal(again.communities.size, 0);
  await again.close();
  await assert.rejects(
    Client.start({ key: "wrong-key", snapshot: bytes, relays: [await deadRelay()] }),
    code("wrong_key"),
  );
});
