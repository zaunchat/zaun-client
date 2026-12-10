// Members without copying every member (`members.lazy`): the community's data without its
// members, one member copied alone, presences on their own, members loaded by id and by name,
// and an event forgetting the copies of its own community only (`node --test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client } = api;

const A = "A".repeat(43);
const B = "B".repeat(43);
const ME = "M".repeat(22);
const ADA = "O".repeat(22);

function fakeRaw() {
  const reads = { community: 0, communityInfo: 0, members: 0, presences: 0 };
  const handlers = {};
  const calls = [];
  const members = { [ADA]: { member_id: ADA, display_name: "Ada" } };
  const info = (id) => ({ id, name: `community ${id[0]}`, me: ME, member_count: 20000, online_count: 512 });
  return {
    reads,
    handlers,
    calls,
    members_: members,
    on(name, f) {
      handlers[name] = f;
    },
    off() {},
    community(id) {
      reads.community++;
      return { ...info(id), members, presences: {} };
    },
    communityInfo(id) {
      reads.communityInfo++;
      return info(id);
    },
    members(id, ids) {
      reads.members++;
      return Object.fromEntries(ids.filter((m) => members[m]).map((m) => [m, members[m]]));
    },
    presences() {
      reads.presences++;
      return [{ member_id: ADA, status: { t: "online" } }];
    },
    async fetchMembersById(id, ids) {
      calls.push(["fetchMembersById", id, ids]);
      return ids;
    },
    async searchMembers(id, query, limit) {
      calls.push(["searchMembers", id, query, limit]);
      return [ADA];
    },
  };
}

test("names, counts and members are read without copying every member", () => {
  const raw = fakeRaw();
  const community = new Client(raw).community(A);
  assert.equal(community.name, "community A");
  assert.equal(community.memberCount, 20000);
  assert.equal(community.onlineCount, 512);
  assert.equal(community.member(ADA).displayName, "Ada");
  assert.equal(community.member(ADA).presence.status, "online");
  assert.equal(community.member("Z".repeat(22)).partial, true);
  assert.equal(raw.reads.community, 0, "the whole cache was never copied");
  assert.equal(community.data.members[ADA].display_name, "Ada", "but it still can be");
  assert.equal(raw.reads.community, 1);
});

test("an event forgets the copies of its own community only", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  client.on("presenceUpdate", () => {});
  assert.equal(client.community(A).name, "community A");
  assert.equal(client.community(B).name, "community B");
  assert.equal(raw.reads.communityInfo, 2);
  raw.handlers.update?.({ community: A, channel: null, actor: null, type: "member.updated", event: {} });
  client.community(A).name;
  client.community(B).name;
  assert.equal(raw.reads.communityInfo, 3, "B was kept");
  raw.handlers.change?.({});
  client.community(B).name;
  assert.equal(raw.reads.communityInfo, 3, "a store write changes no cache");
});

test("members load by id and by name", async () => {
  const raw = fakeRaw();
  const community = new Client(raw).community(A);
  const got = await community.members.fetchById([ADA, community.member("X".repeat(22))]);
  assert.deepEqual(raw.calls[0], ["fetchMembersById", A, [ADA, "X".repeat(22)]]);
  assert.deepEqual([...got.keys()], [ADA, "X".repeat(22)]);
  const found = await community.members.search("ad");
  assert.deepEqual(raw.calls[1], ["searchMembers", A, "ad", 25]);
  assert.equal(found.get(ADA).displayName, "Ada");
});
