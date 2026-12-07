// The outbox with replies, mentions and stickers, and history around a sequence and after
// one, over a stand-in for the WebAssembly client (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const ADA = "A".repeat(22);
const CAT = "K".repeat(22);
const REPLIED = "R".repeat(22);
const cat = {
  expression_id: CAT, kind: { t: "sticker" }, name: "cat", animated: false, mime: "image/png",
  sha3_256: "k".repeat(43), size: 3, width: 8, height: 8, created_at: 1, tag: "😺",
};
const message = (sequence) => ({ message_id: `m${sequence}`.padEnd(22, "x"), sequence, content: `m${sequence}`, mentions: { everyone: false, members: [], roles: [] } });

async function client() {
  const calls = [];
  const data = { me: "M".repeat(22), channels: {}, members: {}, roles: {}, expressions: { [CAT]: cat } };
  const rawClient = {
    on() {},
    community: () => data,
    sendPending: (...a) => (calls.push(["sendPending", ...a]), 7),
    history: (...a) => (calls.push(["history", ...a]), Promise.resolve({ messages: [message(11), message(12)], has_more: true, floor: 0 })),
    historyAround: (...a) => (
      calls.push(["historyAround", ...a]),
      Promise.resolve({ messages: [message(4), message(5), message(6)], has_more_before: false, has_more_after: true, floor: 3, found: true })
    ),
  };
  const api = create({ RawClient: { start: async () => rawClient } }, async () => {});
  const c = await api.Client.start({});
  return { calls, channel: c.community(COMMUNITY).channel(CHANNEL) };
}

test("a reply with mentions and stickers goes through the outbox as one body", async () => {
  const { calls, channel } = await client();
  const pending = channel.sendPending({
    content: `hi <@${ADA}>`,
    reply: REPLIED,
    allowedMentions: { parse: ["users"] },
    stickers: [cat],
  });
  assert.equal(pending, 7);
  assert.deepEqual(calls.at(-1), [
    "sendPending",
    COMMUNITY,
    CHANNEL,
    {
      content: `hi <@${ADA}>`,
      reply_to: REPLIED,
      mentions: { everyone: false, members: [ADA], roles: [] },
      sticker_ids: [CAT],
    },
  ]);
  channel.sendPending("plain");
  assert.deepEqual(calls.at(-1)[3], { content: "plain" });
});

test("the outbox refuses files, embeds and stickers that are not the community's", async () => {
  const { calls, channel } = await client();
  const refused = (o, detail) => assert.throws(() => channel.sendPending(o), (e) => e.code === "bad_argument" && detail.test(e.message));
  refused({ content: "x", files: [{ name: "a.txt", data: new Uint8Array([1]) }] }, /send files and embeds with send/);
  refused({ content: "x", embeds: [{ title: "t" }] }, /send files and embeds with send/);
  refused({ stickers: ["G".repeat(22)] }, /not a sticker/);
  assert.equal(calls.length, 0, "nothing reached the outbox");
});

test("a window around a sequence, and pages after one", async () => {
  const { calls, channel } = await client();
  const w = await channel.historyAround(5, 30);
  assert.deepEqual(calls.at(-1), ["historyAround", COMMUNITY, CHANNEL, 5, 30]);
  assert.deepEqual([...w.messages.values()].map((m) => m.sequence), [4, 5, 6]);
  assert.deepEqual([w.hasMoreBefore, w.hasMoreAfter, w.floor, w.found], [false, true, 3, true]);
  const newer = await channel.messages.fetch({ after: 6, limit: 20 });
  assert.deepEqual(calls.at(-1), ["history", COMMUNITY, CHANNEL, null, 20, 6]);
  assert.deepEqual([...newer.values()].map((m) => m.sequence), [11, 12]);
  await channel.messages.fetch({ before: 4 });
  assert.deepEqual(calls.at(-1), ["history", COMMUNITY, CHANNEL, 4, 50, null]);
});
