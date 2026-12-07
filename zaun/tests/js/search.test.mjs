// Message search: a parsed search bar made into a `message.search` body (names from the cache,
// days in the local time zone), highlights in UTF-16, and paging, over a stand-in for the
// WebAssembly client (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";
import { searchBody, utf16Ranges } from "../../js/search.mjs";

const COMMUNITY = "C".repeat(43);
const GENERAL = "G".repeat(22);
const ADA = "BBBBBBBBBBBBBBBBBBBBBQ";
const DATA = {
  members: { [ADA]: { member_id: ADA, display_name: "Ada Lovelace" } },
  channels: { [GENERAL]: { channel_id: GENERAL, name: "general" } },
};

const filter = (key, value, raw = "x") => ({ kind: "filter", key, raw, value, start: 0, end: 1 });
const parsed = (text, ...tokens) => ({ text, tokens, typing: null });

test("filters resolve against the cache and days are local", () => {
  const body = searchBody(
    parsed(
      "notes",
      filter("from", { name: "ada lovelace" }),
      filter("in", { name: "General" }),
      filter("has", { has: "link" }),
      filter("has", { has: "link" }),
      filter("during", { date: "2026-12-07" }),
      filter("authorType", { author_type: "bot" }),
    ),
    DATA,
    { sort: "oldest" },
  );
  const start = new Date(2026, 11, 7).getTime();
  assert.deepEqual(body, {
    content: "notes",
    author_ids: [ADA],
    channel_ids: [GENERAL],
    has: ["link"],
    after: start - 1,
    before: new Date(2026, 11, 8).getTime(),
    author_type: "bot",
    sort: "oldest",
  });
  const b = searchBody(parsed("", filter("before", { date: "2026-12-07" }), filter("after", { date: "2026-12-01" })), DATA);
  assert.deepEqual(b, { before: start, after: new Date(2026, 11, 2).getTime() - 1 });
});

test("a filter naming no one, malformed, or that Zaun lacks is refused locally", () => {
  const refused = (t) => {
    try {
      searchBody(parsed("", t), DATA);
    } catch (e) {
      return e;
    }
    assert.fail("not refused");
  };
  assert.equal(refused(filter("from", { name: "nobody" })).code, "search");
  assert.match(refused(filter("pinned", { pinned: true })).detail, /not supported/);
  assert.match(refused({ ...filter("has"), error: "unsupported" }).detail, /not supported/);
  assert.match(refused({ ...filter("in"), error: "empty" }).detail, /not valid/);
});

test("highlights count UTF-16 units", () => {
  // "🎉" is one scalar and two UTF-16 units.
  assert.deepEqual(utf16Ranges("🎉 the needle", [[6, 12]]), [[7, 13]]);
  assert.deepEqual(utf16Ranges("ab", [[0, 9]]), [[0, 2]]);
});

test("community.search sends the body and pages with next", async () => {
  const sent = [];
  const page = (n, next) => ({
    hits: [{ message: { message_id: `M${n}`, channel_id: GENERAL, content: "🎉 the needle" },
      highlights: [[6, 12]], after: { message_id: "A", channel_id: GENERAL, content: "later" } }],
    total: 1000, total_capped: true, ...(next ? { next } : {}),
  });
  const api = create({
    RawClient: {}, SimplexClient: {},
    parseSearch: () => parsed("needle", filter("from", { name: "Ada Lovelace" })),
  }, async () => {});
  const raw = {
    on() {}, off() {}, community: () => DATA,
    async searchMessages(community, body) {
      sent.push([community, body]);
      return body.cursor ? page(2) : page(1, "77");
    },
  };
  const c = new api.Client(raw).community(COMMUNITY);
  const first = await c.search("from:\"Ada Lovelace\" needle", { limit: 10 });
  assert.deepEqual(sent[0], [COMMUNITY, { content: "needle", author_ids: [ADA], limit: 10 }]);
  assert.equal(first.totalLabel, "1000+");
  assert.equal(first.hits[0].message.content, "🎉 the needle");
  assert.equal(first.hits[0].message.channel.id, GENERAL);
  assert.deepEqual(first.hits[0].highlights, [[7, 13]]);
  assert.equal(first.hits[0].before, null);
  assert.equal(first.hits[0].after.content, "later");
  assert.ok(first.hasMore);
  const second = await first.next();
  assert.equal(sent[1][1].cursor, "77");
  assert.equal(second.hasMore, false);
  assert.equal(await second.next(), null);
});

test("a prefix shorter than three letters is refused locally, with its token", () => {
  const short = { kind: "text", text: "ab*", error: "invalid", start: 6, end: 9 };
  const ok = { kind: "text", text: "abc*", start: 0, end: 4 };
  let caught;
  try {
    searchBody(parsed("abc* ab*", ok, short), DATA);
  } catch (e) {
    caught = e;
  }
  assert.equal(caught?.code, "search");
  assert.equal(caught.token, short);
  assert.match(caught.detail, /3 letters/);
  assert.deepEqual(searchBody(parsed("abc*", ok), DATA), { content: "abc*" });
});
