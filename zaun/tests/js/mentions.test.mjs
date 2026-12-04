// Mentions: the text helpers, what a post names, and message.mentions resolved from the
// community cache, over a stand-in for the WebAssembly client
// (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const {
  Client, Member, Message, MessageMentions, Role, ZaunError, everyoneMention, parseMentions,
  roleMention, userMention,
} = api;

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const ME = "AAAAAAAAAAAAAAAAAAAAAA";
const ADA = "BBBBBBBBBBBBBBBBBBBBBQ";
const STAFF = "SSSSSSSSSSSSSSSSSSSSSg";
const MODS = "MMMMMMMMMMMMMMMMMMMMMw";

/** A RawClient with one community in its cache that records what it was asked. */
function fakeRaw() {
  const calls = [];
  const handlers = new Map();
  return {
    calls,
    handlers,
    on(name, f) {
      handlers.set(name, f);
    },
    off() {},
    community: () => ({
      me: ME,
      channels: {},
      roles: { [STAFF]: { role_id: STAFF, name: "staff" }, [MODS]: { role_id: MODS, name: "mods" } },
      members: { [ME]: { member_id: ME, role_ids: [STAFF] }, [ADA]: { member_id: ADA, role_ids: [] } },
      capabilities: [],
    }),
    async sendMessageWith(community, channel, body) {
      calls.push(["send", body]);
      return { message_id: "M".repeat(22), sequence: 7, timestamp: 1000 };
    },
    async editMessageWith(community, channel, message, edit) {
      calls.push(["edit", edit]);
      return { sequence: 8 };
    },
  };
}

function setup() {
  const raw = fakeRaw();
  const client = new Client(raw);
  return { raw, client, channel: client.community(COMMUNITY).channel(CHANNEL) };
}

const sent = (raw) => raw.calls.filter((c) => c[0] === "send").map((c) => c[1]);
const edits = (raw) => raw.calls.filter((c) => c[0] === "edit").map((c) => c[1]);

/** One of this member's messages, mentioning Ada. */
const mine = (channel, content = `hi ${userMention(ADA)}`) =>
  new Message(channel, {
    message_id: "M".repeat(22), author: ME, content,
    mentions: { everyone: false, members: [ADA], roles: [] },
  });

test("the text of a mention, for members, roles and everyone", () => {
  const { client } = setup();
  const c = client.community(COMMUNITY);
  assert.equal(userMention(ADA), `<@${ADA}>`);
  assert.equal(userMention(c.member(ADA)), `<@${ADA}>`);
  assert.equal(roleMention(STAFF), `<@&${STAFF}>`);
  assert.equal(c.member(ADA).mention(), `<@${ADA}>`);
  assert.equal(c.role(STAFF).mention(), `<@&${STAFF}>`);
  assert.equal(everyoneMention, "@everyone");
});

test("parseMentions reads each well-formed id once, within the limits", () => {
  // `<@ x` and `<@&` are not tags; the well-formed tags right after them still count.
  const text = `hi <@ x <@${ME}> <@${ADA}> <@!${ADA}> <@&<@&${STAFF}> @everyone <@${ADA}x> <@&short>`;
  assert.deepEqual(parseMentions(text), { everyone: true, members: [ME, ADA], roles: [STAFF] });
  const many = Array.from({ length: 60 }, (_, n) => `<@${String(n).padStart(21, "0")}A>`).join(" ");
  assert.equal(parseMentions(many).members.length, 50);
  assert.deepEqual(parseMentions("plain"), { everyone: false, members: [], roles: [] });
});

test("a post notifies only whom it names; the content alone notifies nobody", async () => {
  const { raw, client, channel } = setup();
  const c = client.community(COMMUNITY);
  await channel.send(`hi ${userMention(ADA)} @everyone`);
  await channel.send({
    content: `hi ${c.member(ADA)}`,
    mentions: { members: [c.member(ADA), ADA], roles: [c.role(STAFF)], everyone: true },
  });
  const [plain, named] = sent(raw);
  assert.equal(plain.mentions, undefined);
  assert.deepEqual(named.mentions, { everyone: true, members: [ADA], roles: [STAFF] });
});

test("allowedMentions lets the mentions the content shows notify, by kind or by id", async () => {
  const { raw, channel } = setup();
  const content = `${userMention(ADA)} ${userMention(ME)} ${roleMention(STAFF)} ${roleMention(MODS)} @everyone`;
  await channel.send({ content, allowedMentions: { parse: ["users", "everyone"] } });
  await channel.send({ content, allowedMentions: { users: [ADA], roles: [MODS] } });
  await channel.send({ content, allowedMentions: { parse: [] } });
  const [kinds, ids, none] = sent(raw);
  assert.deepEqual(kinds.mentions, { everyone: true, members: [ADA, ME], roles: [] });
  assert.deepEqual(ids.mentions, { everyone: false, members: [ADA], roles: [MODS] });
  assert.deepEqual(none.mentions, { everyone: false, members: [], roles: [] });
});

test("too many mentions are refused before anything is sent", async () => {
  const { raw, channel } = setup();
  const roles = Array.from({ length: 21 }, (_, n) => `${String(n).padStart(21, "0")}A`);
  await assert.rejects(channel.send({ content: "x", mentions: { roles } }), (e) => e instanceof ZaunError && e.code === "bad_argument");
  assert.equal(sent(raw).length, 0);
});

test("an edit naming no mentions sends none, so the message keeps its own", async () => {
  const { raw, channel } = setup();
  const m = mine(channel);
  await m.edit(`bye ${userMention(ADA)} @everyone`);
  await m.edit({ content: "again", embeds: [] });
  const [text, embeds] = edits(raw);
  assert.equal("mentions" in text, false);
  assert.equal("mentions" in embeds, false);
  assert.deepEqual(m.mentions.toJSON(), { everyone: false, members: [ADA], roles: [] });
});

test("an edit notifies only whom it names, and the message takes them", async () => {
  const { raw, client, channel } = setup();
  const c = client.community(COMMUNITY);
  const m = mine(channel);
  await m.edit({ content: "staff, look", mentions: { roles: [c.role(STAFF)], users: [ADA, c.member(ADA)] } });
  await m.edit({ mentions: {} });
  const [named, cleared] = edits(raw);
  assert.deepEqual(named, {
    content: "staff, look",
    mentions: { everyone: false, members: [ADA], roles: [STAFF] },
  });
  // Text not given stays; `{}` names nobody, which clears them.
  assert.deepEqual(cleared, { content: "staff, look", mentions: { everyone: false, members: [], roles: [] } });
  assert.equal(m.mentions.empty, true);
});

test("an edit's allowedMentions reads the text the message is left with", async () => {
  const { raw, channel } = setup();
  const content = `${userMention(ADA)} ${userMention(ME)} ${roleMention(STAFF)} ${roleMention(MODS)} @everyone`;
  const m = mine(channel, content);
  await m.edit({ allowedMentions: { parse: ["users", "everyone"] } });
  await m.edit({ content: `${userMention(ADA)} ${roleMention(MODS)}`, allowedMentions: { users: [ADA], roles: [MODS] } });
  await m.edit({ allowedMentions: { parse: [] } });
  const [kept, ids, none] = edits(raw);
  assert.deepEqual(kept.mentions, { everyone: true, members: [ADA, ME], roles: [] });
  assert.deepEqual(ids.mentions, { everyone: false, members: [ADA], roles: [MODS] });
  assert.deepEqual(none.mentions, { everyone: false, members: [], roles: [] });
  assert.deepEqual(m.mentions.toJSON(), { everyone: false, members: [], roles: [] });
});

test("too many mentions on an edit are refused before anything is sent", async () => {
  const { raw, channel } = setup();
  const m = mine(channel);
  const members = Array.from({ length: 51 }, (_, n) => `${String(n).padStart(21, "0")}A`);
  await assert.rejects(m.edit({ mentions: { members } }), (e) => e instanceof ZaunError && e.code === "bad_argument");
  assert.equal(edits(raw).length, 0);
  assert.deepEqual(m.mentions.toJSON(), { everyone: false, members: [ADA], roles: [] });
});

test("message.mentions resolves members and roles from the cache", () => {
  const { client, channel } = setup();
  const m = new Message(channel, {
    message_id: "M".repeat(22),
    content: "hi",
    mentions: { everyone: false, members: [ADA], roles: [MODS] },
  });
  assert.ok(m.mentions instanceof MessageMentions);
  assert.deepEqual([...m.mentions.members.keys()], [ADA]);
  assert.ok(m.mentions.users.get(ADA) instanceof Member);
  assert.ok(m.mentions.roles.get(MODS) instanceof Role);
  assert.equal(m.mentions.has(ADA), true);
  assert.equal(m.mentions.has(client.community(COMMUNITY).role(MODS)), true);
  assert.equal(m.mentions.has(ME), false);
  assert.equal(m.mentionsMe, false);
  assert.deepEqual(m.mentions.toJSON(), { everyone: false, members: [ADA], roles: [MODS] });
});

test("mentionsMe counts this member's roles and @everyone; silent says it notifies nobody", () => {
  const { channel } = setup();
  const msg = (mentions, flags = 0) => new Message(channel, { message_id: "M".repeat(22), mentions, flags });
  assert.equal(msg({ everyone: false, members: [], roles: [STAFF] }).mentionsMe, true);
  assert.equal(msg({ everyone: true, members: [], roles: [] }).mentionsMe, true);
  const everyone = msg({ everyone: true, members: [], roles: [] });
  assert.equal(everyone.mentions.has(ME, { ignoreEveryone: true }), false);
  assert.equal(msg({ everyone: false, members: [], roles: [STAFF] }).mentions.has(ME, { ignoreRoles: true }), false);
  assert.equal(msg({ everyone: false, members: [ME], roles: [] }, 4096).silent, true);
  assert.equal(msg({ everyone: false, members: [], roles: [] }).mentions.empty, true);
});

test("events carry mentions: a new message has them, an edit's only when it changed them", () => {
  const { raw } = setup();
  const seen = [];
  const client = new Client(raw);
  client.on("messageCreate", (m) => seen.push(m.mentions?.toJSON() ?? null));
  client.on("messageUpdate", (m) => seen.push(m.mentions?.toJSON() ?? null));
  raw.handlers.get("message")({
    community: COMMUNITY, channel: CHANNEL, id: "M".repeat(22), author: ADA, content: "hi",
    mentions: { everyone: false, members: [ME], roles: [] },
  });
  raw.handlers.get("update")({
    community: COMMUNITY, channel: CHANNEL, actor: ADA, type: "message.updated",
    event: { message_id: "M".repeat(22), content: "edited" },
  });
  raw.handlers.get("update")({
    community: COMMUNITY, channel: CHANNEL, actor: ADA, type: "message.updated",
    event: { message_id: "M".repeat(22), content: "edited", mentions: { everyone: true, members: [], roles: [STAFF] } },
  });
  assert.deepEqual(seen, [
    { everyone: false, members: [ME], roles: [] },
    null,
    { everyone: true, members: [], roles: [STAFF] },
  ]);
});
