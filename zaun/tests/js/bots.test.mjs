// Bots from JS: commands, interactions and components over a stand-in for the WebAssembly
// client that records its calls (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client, ActionRowBuilder, ButtonBuilder, ModalBuilder, TextInputBuilder, CommandBuilder, MessageFlags } = api;

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const BOT = "B".repeat(22);

function fakeRaw(data = {}) {
  const calls = [];
  const handlers = {};
  return {
    calls,
    handlers,
    on(name, f) {
      handlers[name] = f;
    },
    off() {},
    community: () => ({ me: "ME", is_owner: true, channels: {}, roles: {}, members: {}, commands: {}, bots: {}, ...data }),
    permissions: () => ({ permissions: String((1n << 0n) | (1n << 27n)) }),
    async command(community, channel, name, body) {
      calls.push([name, channel ?? null, body]);
      if (name === "interaction.create") return { interaction_id: "I".repeat(22) };
      if (name === "command.set") return { commands: body.commands.map((c, i) => ({ ...c, command_id: `${i}`.padStart(22, "K") })) };
      return {};
    },
  };
}

function setup(data) {
  const raw = fakeRaw(data);
  return { raw, client: new Client(raw) };
}

test("a member runs a command, clicks a button and submits a modal as interaction.create", async () => {
  const { raw, client } = setup();
  const channel = client.community(COMMUNITY).channel(CHANNEL);
  await channel.invokeCommand({ command_id: "K".repeat(22) }, [{ name: "q", type: 3, value: "x" }]);
  await channel.submitModal("M".repeat(22), "fb", [{ custom_id: "t", value: "hi" }]);
  const types = raw.calls.map(([n, ch, b]) => [n, ch, b.type]);
  assert.deepEqual(types, [
    ["interaction.create", CHANNEL, 2],
    ["interaction.create", CHANNEL, 5],
  ]);
  assert.equal(raw.calls[1][2].data.modal_id, "M".repeat(22));
});

test("invokeCommand takes a slash command's name", async () => {
  const { raw, client } = setup({ commands: {
    ["K".repeat(22)]: { command_id: "K".repeat(22), name: "help", type: 1, bot_id: BOT },
    ["L".repeat(22)]: { command_id: "L".repeat(22), name: "dup", type: 1, bot_id: BOT },
    ["N".repeat(22)]: { command_id: "N".repeat(22), name: "dup", type: 1, bot_id: BOT },
  } });
  const channel = client.community(COMMUNITY).channel(CHANNEL);
  await channel.invokeCommand("help");
  await channel.invokeCommand("Q".repeat(22));
  assert.equal(raw.calls[0][2].data.command_id, "K".repeat(22));
  assert.equal(raw.calls[1][2].data.command_id, "Q".repeat(22));
  await assert.rejects(channel.invokeCommand("dup"), /more than one/);
  await assert.rejects(channel.invokeCommand("nope"), /no command/);
});

test("a bot answers with builders, ephemerally, and by deferring", async () => {
  const { raw, client } = setup();
  let interaction;
  client.on("interactionCreate", (i) => (interaction = i));
  raw.handlers.update({
    community: COMMUNITY, channel: CHANNEL, actor: null, type: "interaction.created",
    event: { interaction_id: "I".repeat(22), type: 2, bot_id: BOT, channel_id: CHANNEL,
      member: { member_id: "ME" }, data: { command_id: "K".repeat(22), name: "ping", type: 1,
      options: [{ name: "n", type: 4, value: 3 }] } },
  });
  assert.equal(interaction.commandName, "ping");
  assert.equal(interaction.option("n"), 3);
  const row = new ActionRowBuilder().addComponents(new ButtonBuilder().setCustomId("again").setLabel("Again"));
  await interaction.reply({ content: "pong", components: [row] });
  await interaction.reply({ content: "secret", ephemeral: true });
  await interaction.defer({ ephemeral: true });
  await interaction.showModal(new ModalBuilder().setCustomId("fb").setTitle("Feedback")
    .addField("Text", new TextInputBuilder().setCustomId("t").setStyle(2)));
  const [reply, secret, deferred, modal] = raw.calls.map((c) => c[2]);
  assert.equal(reply.type, 4);
  assert.deepEqual(reply.data.components[0].components[0], { type: 2, style: 1, custom_id: "again", label: "Again" });
  assert.equal(secret.data.flags, MessageFlags.Ephemeral);
  assert.deepEqual([deferred.type, deferred.data.flags], [5, MessageFlags.Ephemeral]);
  assert.equal(modal.type, 9);
  assert.equal(modal.data.components[0].type, 18);
});

test("live interaction events reach the member as typed events", () => {
  const { raw, client } = setup();
  const seen = [];
  for (const name of ["modalOpen", "autocomplete", "interactionFail", "interactionReply", "botUpdate", "commandsUpdate"]) {
    client.on(name, (...args) => seen.push([name, args]));
  }
  const send = (type, event) => raw.handlers.update({ community: COMMUNITY, channel: CHANNEL, actor: null, type, event });
  send("interaction.modal", { interaction_id: "I".repeat(22), custom_id: "fb", title: "T", components: [] });
  send("interaction.autocomplete", { interaction_id: "I".repeat(22), choices: [{ name: "a", value: "a" }] });
  send("interaction.failed", { interaction_id: "I".repeat(22), reason: "timeout" });
  send("interaction.message", { interaction_id: "I".repeat(22), op: "created", message: { message_id: "E".repeat(22), content: "only you", flags: 64 } });
  send("bot.updated", { bot_id: BOT, name: "Ping" });
  send("command.updated", { bot_id: BOT, commands: [] });
  assert.deepEqual(seen.map(([n]) => n), ["modalOpen", "autocomplete", "interactionFail", "interactionReply", "botUpdate", "commandsUpdate"]);
  assert.equal(seen[0][1][0].channel.id, CHANNEL);
  assert.equal(seen[3][1][0].message.content, "only you");
  assert.equal(seen[3][1][0].message.flags, 64);
});

test("set_commands sends builders as wire objects; canUse follows the command's permissions", async () => {
  const { raw, client } = setup({ is_owner: false, members: { ME: { member_id: "ME", role_ids: [] } } });
  const community = client.community(COMMUNITY);
  const set = await community.setCommands([new CommandBuilder().setName("ping").setDescription("Ping")]);
  assert.equal(raw.calls[0][2].commands[0].name, "ping");
  assert.equal(set[0].command_id.length, 22);
  const me = community.me;
  assert.equal(me.canUse({ name: "x" }, CHANNEL), true);
  assert.equal(me.canUse({ name: "x", default_member_permissions: "256" }, CHANNEL), false);
  assert.equal(me.canUse({ name: "x", default_member_permissions: "0" }, CHANNEL), false, "owner only");
});

test("the owner sets and clears a bot's settings and reads them back", async () => {
  const { raw, client } = setup();
  const values = { greeting: "hi", token: "••••" };
  raw.command = async (community, channel, name, body) => {
    raw.calls.push([name, channel ?? null, body]);
    return { values };
  };
  const c = client.community(COMMUNITY);
  assert.deepEqual(await c.configureBot({ bot_id: BOT }, { token: "s3cret", greeting: "hi", media: null }), values);
  assert.deepEqual(await c.botConfig(BOT), values);
  assert.deepEqual(raw.calls, [
    ["bot.configure", null, { bot_id: BOT, set: { token: "s3cret", greeting: "hi" }, unset: ["media"] }],
    ["bot.configure", null, { bot_id: BOT }],
  ]);
});

test("a bot's replies and edits name their mentions as posts and edits do", async () => {
  const { raw, client } = setup();
  const ADA = "BBBBBBBBBBBBBBBBBBBBBQ";
  const STAFF = "SSSSSSSSSSSSSSSSSSSSSg";
  let interaction;
  client.on("interactionCreate", (i) => (interaction = i));
  raw.handlers.update({
    community: COMMUNITY, channel: CHANNEL, actor: null, type: "interaction.created",
    event: { interaction_id: "I".repeat(22), type: 2, bot_id: BOT, channel_id: CHANNEL,
      member: { member_id: "ME" }, data: { command_id: "K".repeat(22), name: "ping", type: 1 } },
  });
  const shown = `<@${ADA}> <@&${STAFF}> @everyone`;
  await interaction.reply(shown);
  await interaction.reply({ content: shown, allowedMentions: { parse: ["users"] } });
  await interaction.followUp({ content: "staff", mentions: { roles: [STAFF] } });
  await interaction.editReply({ content: "edited" });
  await interaction.editReply({ mentions: {} });
  await interaction.update({ content: shown, allowedMentions: { roles: [STAFF] } });
  const bodies = raw.calls.map(([name, , body]) => [name, (body.data ?? body).mentions]);
  assert.deepEqual(bodies, [
    ["interaction.respond", undefined],
    ["interaction.respond", { everyone: false, members: [ADA], roles: [] }],
    ["interaction.followup", { everyone: false, members: [], roles: [STAFF] }],
    ["interaction.original.edit", undefined],
    ["interaction.original.edit", { everyone: false, members: [], roles: [] }],
    ["interaction.respond", { everyone: false, members: [], roles: [STAFF] }],
  ]);
  const many = Array.from({ length: 51 }, (_, n) => `${String(n).padStart(21, "0")}A`);
  await assert.rejects(interaction.reply({ content: "x", mentions: { members: many } }), (e) => e.code === "bad_argument");
  assert.equal(raw.calls.length, 6);
});

test("installBot and updateBot send a registry source only when given", async () => {
  const { raw, client } = setup();
  const community = client.community(COMMUNITY);
  const source = { catalog: "Ab9vQ1uN2mR8sT0pW4yZ6A", signature: "AcAST0Kd", history: "Hs9vQ1uN2mR8sT0pW4yZ6A" };
  await community.installBot("K".repeat(22), { source });
  await community.installBot("K".repeat(22), { grants: { permissions: "0" } });
  await community.updateBot(BOT, "K".repeat(22), { source: { catalog: source.catalog, signature: "S" } });
  await community.updateBot(BOT, "K".repeat(22));
  const bodies = raw.calls.map(([n, , b]) => [n, JSON.parse(JSON.stringify(b)).source ?? null]);
  assert.deepEqual(bodies, [
    ["bot.install", source],
    ["bot.install", null],
    ["bot.update", { catalog: source.catalog, signature: "S" }],
    ["bot.update", null],
  ]);
});

test("registry checks answer with a report, never a rejection, even without the module", async () => {
  const { verifyCatalog, verifyHistory, inspectPackage, registryKeyId } = api;
  for (const report of [
    await verifyCatalog(new Uint8Array(1), "sig", ["key"]),
    await verifyCatalog("not bytes", "sig", 42),
    await verifyCatalog(new Uint8Array(1), "sig", ["key"], null),
    await verifyHistory(new Uint8Array(1), "sig", ["key"], "a.b", new Uint8Array(1), null),
    await verifyHistory(new Uint8Array(1), "sig", ["key"], "a.b", new Uint8Array(1)),
    await inspectPackage(new Uint8Array(1)),
    await registryKeyId("key"),
  ]) {
    assert.equal(report.ok ?? report.valid, false);
    assert.equal(report.errors[0].code, "E-PARSE");
    assert.ok(report.errors[0].hint.length > 0);
  }
});
