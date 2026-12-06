// Presence from JS: set status and activity, read presences and custom status, and the
// presence events, over a stand-in for the WebAssembly client (`node --test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client } = api;

const COMMUNITY = "C".repeat(43);
const ME = "M".repeat(22);
const OTHER = "O".repeat(22);

function fakeRaw() {
  const calls = [];
  const handlers = {};
  const data = {
    me: ME,
    is_owner: false,
    channels: {},
    roles: {},
    commands: {},
    bots: {},
    members: { [OTHER]: { member_id: OTHER, display_name: "Ada", status_text: "Out for lunch", status_emoji: "🍔" } },
    presences: {
      [OTHER]: { member_id: OTHER, status: { t: "dnd" }, activity: { type: "listening", name: "lofi radio" } },
    },
  };
  return {
    calls,
    handlers,
    on(name, f) {
      handlers[name] = f;
    },
    off() {},
    community: () => data,
    setPresence(status, activity) {
      calls.push(["setPresence", status, activity]);
      return status !== "bogus";
    },
    async command(community, channel, name, body) {
      calls.push([name, body]);
      return { member_id: ME, status_text: body.text };
    },
  };
}

test("presence and custom status are read from the cache", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const community = client.community(COMMUNITY);
  const ada = community.member(OTHER);
  assert.deepEqual(ada.presence, { status: "dnd", activity: { type: "listening", name: "lofi radio" } });
  assert.equal(ada.statusText, "Out for lunch");
  assert.equal(ada.statusEmoji, "🍔");
  const list = community.presences;
  assert.equal(list.length, 1);
  assert.equal(list[0].member.id, OTHER);
  assert.equal(list[0].status, "dnd");
  assert.deepEqual(community.me.presence, { status: "offline", activity: null });
});

test("setPresence goes to the raw client; setStatusText is member.status.set", async () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  assert.equal(client.setPresence("idle", { type: "playing", name: "chess" }), true);
  assert.deepEqual(raw.calls[0], ["setPresence", "idle", { type: "playing", name: "chess" }]);
  assert.equal(client.setPresence("bogus"), false);
  const community = client.community(COMMUNITY);
  await community.setStatusText("brb", { emoji: "☕", expiresAt: 1000 });
  assert.deepEqual(raw.calls.at(-1), ["member.status.set", { text: "brb", emoji: "☕", expires_at: 1000 }]);
});

test("presence events become presenceUpdate and presencesReady", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const seen = [];
  client.on("presenceUpdate", (p) => seen.push(["update", p.member.id, p.status, p.activity?.name ?? null]));
  client.on("presencesReady", (c) => seen.push(["ready", c.id]));
  raw.handlers.presences({ community: COMMUNITY });
  raw.handlers.update({
    community: COMMUNITY,
    type: "signal.presence",
    event: { presences: [{ member_id: OTHER, status: { t: "offline" } }] },
  });
  assert.deepEqual(seen, [["ready", COMMUNITY], ["update", OTHER, "offline", null]]);
});

test("a signal.presence list becomes one presenceUpdate per member", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const seen = [];
  client.on("presenceUpdate", (p) => seen.push([p.member.id, p.status, p.activity?.name ?? null]));
  raw.handlers.update({
    community: COMMUNITY,
    type: "signal.presence",
    event: {
      presences: [
        { member_id: OTHER, status: { t: "idle" }, activity: { type: "playing", name: "chess" } },
        { member_id: ME, status: { t: "online" } },
      ],
    },
  });
  assert.deepEqual(seen, [[OTHER, "idle", "chess"], [ME, "online", null]]);
});
