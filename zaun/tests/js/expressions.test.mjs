// Custom emoji and stickers in the JS API, over a fake raw client: the catalogue from the
// cache, the calls by name, blob URLs made once per image, sticker messages and events.
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";
import { emojiMarkup, findEmoji } from "../../js/expressions.mjs";

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const WAVE = "W".repeat(22);
const CAT = "K".repeat(22);
const wave = {
  expression_id: WAVE, kind: { t: "emoji" }, name: "wave", animated: false, mime: "image/png",
  sha3_256: "h".repeat(43), size: 3, width: 8, height: 8, created_at: 1,
};
const cat = { ...wave, expression_id: CAT, kind: { t: "sticker" }, name: "Cat", tag: "😺", sha3_256: "k".repeat(43) };

function fakeRaw() {
  const calls = [];
  const handlers = {};
  const data = { me: "M".repeat(22), channels: {}, members: {}, roles: {}, expressions: { [WAVE]: wave, [CAT]: cat } };
  const rawClient = {
    on(name, f) {
      handlers[name] = f;
    },
    community: () => data,
    createEmoji: (...a) => (calls.push(["createEmoji", ...a]), Promise.resolve(wave)),
    renameExpression: (...a) => (calls.push(["renameExpression", ...a]), Promise.resolve(wave)),
    deleteExpression: (...a) => (calls.push(["deleteExpression", ...a]), Promise.resolve({})),
    sendStickers: (...a) => (calls.push(["sendStickers", ...a]), Promise.resolve({})),
    react: (...a) => (calls.push(["react", ...a]), Promise.resolve({})),
    expressionBytes: (...a) => (calls.push(["expressionBytes", ...a]), Promise.resolve(new Uint8Array([1, 2, 3]))),
  };
  const raw = { RawClient: { start: async () => rawClient } };
  return { raw, calls, handlers };
}

test("emoji markup round-trips through findEmoji", () => {
  const text = `hi ${emojiMarkup(wave)} and ${emojiMarkup({ ...cat, animated: true, name: "dance" })}`;
  const found = findEmoji(text);
  assert.deepEqual(found.map((f) => [f.name, f.id, f.animated]), [["wave", WAVE, false], ["dance", CAT, true]]);
  assert.equal(text.slice(found[0].index, found[0].index + found[0].length), `<:wave:${WAVE}>`);
});

test("the catalogue comes from the cache by kind, and calls go by community", async () => {
  const { raw, calls } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  assert.deepEqual(community.emojis.map((e) => e.name), ["wave"]);
  assert.deepEqual(community.stickers.map((e) => e.name), ["Cat"]);
  assert.equal(community.expression(CAT).tag, "😺");
  assert.equal(community.expression("nope"), null);
  await community.createEmoji("wave", new Uint8Array([1]), "image/png");
  await community.renameExpression(WAVE, "hello");
  await community.deleteExpression(WAVE);
  assert.deepEqual(calls.map((c) => c[0]), ["createEmoji", "renameExpression", "deleteExpression"]);
  assert.deepEqual(calls[1].slice(1), [COMMUNITY, WAVE, "hello"]);
});

test("a blob URL is made once per image", async () => {
  const { raw, calls } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  assert.equal(community.cachedExpressionUrl(wave), null);
  const first = await community.expressionUrl(wave);
  const again = await community.expressionUrl(wave);
  assert.equal(first, again);
  assert.equal(community.cachedExpressionUrl(wave), first);
  assert.equal(calls.filter((c) => c[0] === "expressionBytes").length, 1);
  community.releaseExpressionUrls();
  assert.equal(community.cachedExpressionUrl(wave), null);
});

test("stickers go by id, a message resolves them, and a custom reaction is its markup", async () => {
  const { raw, calls } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  const channel = community.channel(CHANNEL);
  await channel.sendStickers([cat, "G".repeat(22)]);
  assert.deepEqual(calls.at(-1), ["sendStickers", COMMUNITY, CHANNEL, "", [CAT, "G".repeat(22)]]);
  const message = new api.Message(channel, { message_id: "X".repeat(22), sticker_ids: [CAT, "G".repeat(22)] });
  assert.deepEqual(message.stickers, [cat, null]);
  await message.reactWith(wave);
  assert.equal(calls.at(-1)[4], `<:wave:${WAVE}>`);
});

test("catalogue events reach the API with the community and the expression", async () => {
  const { raw, handlers } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const seen = [];
  client.on("expressionCreate", (c, e) => seen.push(["create", c.id, e.name]));
  client.on("expressionDelete", (c, id, kind) => seen.push(["delete", c.id, id, kind]));
  const update = (type, body) => handlers.update?.({ community: COMMUNITY, channel: null, actor: null, type, event: body });
  update("expression.created", { expression: wave, rev: "r1" });
  update("expression.deleted", { expression_id: WAVE, kind: { t: "emoji" }, rev: "r2" });
  assert.deepEqual(seen, [["create", COMMUNITY, "wave"], ["delete", COMMUNITY, WAVE, "emoji"]]);
});
