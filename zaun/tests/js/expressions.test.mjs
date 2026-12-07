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
    createSticker: (...a) => (calls.push(["createSticker", ...a]), Promise.resolve(cat)),
    updateExpression: (...a) => (calls.push(["updateExpression", ...a]), Promise.resolve(cat)),
    renameExpression: (...a) => (calls.push(["renameExpression", ...a]), Promise.resolve(wave)),
    deleteExpression: (...a) => (calls.push(["deleteExpression", ...a]), Promise.resolve({})),
    sendMessageWith: (...a) => (calls.push(["sendMessageWith", ...a]), Promise.resolve({ message_id: "S".repeat(22), sequence: 9, timestamp: 1 })),
    expressionQuota: () => ({ emojis: 1, max_emojis: 50, stickers: 1, max_stickers: 5, bytes: 6, max_bytes: 1024 }),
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
  const sent = await channel.sendStickers([cat]);
  assert.deepEqual(calls.at(-1), ["sendMessageWith", COMMUNITY, CHANNEL, { content: "", sticker_ids: [CAT] }]);
  assert.deepEqual(sent.stickerIds, [CAT]);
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

test("send takes up to 3 of the community's stickers and refuses others before anything leaves", async () => {
  const { raw, calls } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const channel = client.community(COMMUNITY).channel(CHANNEL);
  const sent = await channel.send({ content: "look", stickers: [CAT] });
  assert.deepEqual(calls.at(-1)[3], { content: "look", sticker_ids: [CAT] });
  assert.deepEqual(sent.stickerIds, [CAT]);
  const refused = async (stickers, detail) => {
    const before = calls.length;
    await assert.rejects(channel.send({ stickers }), (e) => e.code === "bad_argument" && detail.test(e.message));
    assert.equal(calls.length, before, "nothing sent");
  };
  await refused([WAVE], /emoji, not a sticker/);
  await refused(["G".repeat(22)], /not a sticker of this community/);
  await refused([CAT, CAT], /twice/);
  await refused([CAT, CAT, CAT, CAT], /at most 3/);
});

test("the quota comes from the raw client, and is null when it has none", async () => {
  const { raw } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  assert.deepEqual(community.expressionQuota, { emojis: 1, max_emojis: 50, stickers: 1, max_stickers: 5, bytes: 6, max_bytes: 1024 });
  client.raw.expressionQuota = () => null;
  assert.equal(community.expressionQuota, null);
});

test("a sticker's related emoji is optional, and an update can clear it", async () => {
  const { raw, calls } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  const bytes = new Uint8Array([1]);
  await community.createSticker({ name: "Cat", bytes, mime: "image/png" });
  assert.deepEqual(calls.at(-1), ["createSticker", COMMUNITY, "Cat", null, null, bytes, "image/png"]);
  await community.createSticker({ name: "Cat", tag: "😺", bytes, mime: "image/png" });
  assert.equal(calls.at(-1)[4], "😺");
  await community.updateExpression(CAT, { tag: null });
  assert.deepEqual(calls.at(-1), ["updateExpression", COMMUNITY, CAT, { tag: null }]);
});
