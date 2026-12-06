// The spec-review additions in JS over a stand-in for the WebAssembly client (`node --test`):
// unread counts and voice capacity from the cache, the owner's recovery-key calls, bulk bans
// and raid triage, and the event for a host not delegated the address dialled.
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {}, voiceConsentText: (p) => (p === "relay" ? "relay text" : undefined) }, async () => {});
const { Client, voiceConsentText } = api;

const COMMUNITY = "C".repeat(43);
const GENERAL = "G".repeat(22);
const LOUNGE = "L".repeat(22);
const BIG = "B".repeat(22);

function fakeRaw() {
  const calls = [];
  const handlers = new Map();
  const data = {
    me: "M".repeat(22),
    is_owner: true,
    channels: {
      [GENERAL]: { channel_id: GENERAL, name: "general", kind: { t: "text" } },
      [LOUNGE]: { channel_id: LOUNGE, name: "lounge", kind: { t: "voice" }, user_limit: 25 },
      [BIG]: { channel_id: BIG, name: "big", kind: { t: "voice" }, user_limit: 4 },
    },
    roles: {},
    commands: {},
    bots: {},
    members: {},
    presences: {},
    unread: { [GENERAL]: 7 },
    voice_mesh_max: null,
    voice_policy: null,
  };
  return {
    calls,
    data,
    emit: (name, v) => handlers.get(name)?.(v),
    on(name, f) {
      handlers.set(name, f);
    },
    off() {},
    community: () => data,
    recoveryStatus: (c) => (calls.push(["recoveryStatus", c]), { held: true, exported_at: null }),
    exportRecoveryKey: (c) => (calls.push(["exportRecoveryKey", c]), "zaun-recovery-v1.x"),
    forgetRecoveryKey: (c, force) => calls.push(["forgetRecoveryKey", c, force]),
    recoverRoot: async (c, text) => (calls.push(["recoverRoot", c, text]), 5),
    approveExport: (c, hash) => (calls.push(["approveExport", c, hash]), '{"bytes":"","sig":""}'),
    command: async (c, ch, name, body) => (calls.push(["command", c, ch, name, body]), { banned: [], refused: [] }),
    fetchMembersJoinedAfter: async (c, ms) => (calls.push(["joinedAfter", c, ms]), ["N".repeat(22)]),
  };
}

test("unread counts, voice capacity and the voice policy come from the cache", () => {
  const raw = fakeRaw();
  const c = new Client(raw).community(COMMUNITY);
  assert.equal(c.channel(GENERAL).unread, 7);
  assert.equal(c.channel(LOUNGE).unread, 0);
  assert.equal(c.channel(GENERAL).voiceCapacity, null, "not a voice channel");
  // Until a welcome names the host's voice (or where voice is off) there is no capacity.
  assert.equal(c.channel(LOUNGE).voiceCapacity, null);
  assert.equal(c.voicePolicy, null);
  raw.data.voice_mesh_max = 6;
  raw.data.voice_policy = "relay";
  assert.equal(c.channel(LOUNGE).voiceCapacity, 6, "min(user_limit, mesh_max)");
  assert.equal(c.channel(BIG).voiceCapacity, 4);
  assert.equal(c.voicePolicy, "relay");
});

test("the owner's recovery-key calls reach the raw client by id", async () => {
  const raw = fakeRaw();
  const c = new Client(raw).community(COMMUNITY);
  assert.deepEqual(c.recoveryStatus(), { held: true, exported_at: null });
  assert.equal(c.exportRecoveryKey(), "zaun-recovery-v1.x");
  c.forgetRecoveryKey();
  c.forgetRecoveryKey({ force: true });
  assert.equal(await c.recoverRoot(), 5);
  assert.equal(await c.recoverRoot("zaun-recovery-v1.y"), 5);
  assert.equal(c.approveExport("h"), '{"bytes":"","sig":""}');
  assert.deepEqual(raw.calls, [
    ["recoveryStatus", COMMUNITY],
    ["exportRecoveryKey", COMMUNITY],
    ["forgetRecoveryKey", COMMUNITY, false],
    ["forgetRecoveryKey", COMMUNITY, true],
    ["recoverRoot", COMMUNITY, undefined],
    ["recoverRoot", COMMUNITY, "zaun-recovery-v1.y"],
    ["approveExport", COMMUNITY, "h"],
  ]);
});

test("a bulk ban names every member and a raid's joiners come back as members", async () => {
  const raw = fakeRaw();
  const c = new Client(raw).community(COMMUNITY);
  const a = "A".repeat(22);
  await c.members.ban([a, c.member("D".repeat(22))], { reason: "raid", deleteMessagesSeconds: 3600 });
  assert.deepEqual(raw.calls[0], ["command", COMMUNITY, undefined, "member.ban", {
    member_ids: [a, "D".repeat(22)], reason: "raid", delete_messages_s: 3600, revoke_invites: true,
  }]);
  const since = new Date(1_700_000_000_000);
  const joined = await c.members.fetchJoinedAfter(since);
  assert.deepEqual(raw.calls[1], ["joinedAfter", COMMUNITY, 1_700_000_000_000]);
  assert.deepEqual([...joined.keys()], ["N".repeat(22)]);
});

test("a host not delegated the address dialled is its own event", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const seen = [];
  client.on("hostNotDelegated", (community) => seen.push(community.id));
  raw.emit("hostNotDelegated", { community: COMMUNITY });
  assert.deepEqual(seen, [COMMUNITY]);
});

test("the voice consent question comes from the module", async () => {
  assert.equal(await voiceConsentText("relay"), "relay text");
  assert.equal(await voiceConsentText("nope"), null);
});
