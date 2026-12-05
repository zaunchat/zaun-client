// The viewed channel from JS: `channel.view()` and `client.setViewing(community, channel |
// null)` reach the raw client by id, over a stand-in for the WebAssembly client (`node --test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client } = api;

const COMMUNITY = "C".repeat(43);
const GENERAL = "G".repeat(22);

function fakeRaw() {
  const calls = [];
  const data = {
    me: "M".repeat(22),
    is_owner: false,
    channels: { [GENERAL]: { id: GENERAL, name: "general", type: "text", typing: "named" } },
    roles: {},
    commands: {},
    bots: {},
    members: {},
    presences: {},
  };
  return {
    calls,
    on() {},
    off() {},
    community: () => data,
    setViewing(community, channel) {
      calls.push(["setViewing", community, channel]);
      return true;
    },
  };
}

test("channel.view() says this channel is the one viewed in its community", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const general = client.community(COMMUNITY).channel(GENERAL);
  assert.equal(general.view(), true);
  assert.deepEqual(raw.calls, [["setViewing", COMMUNITY, GENERAL]]);
});

test("client.setViewing takes handles or ids, and null clears the view", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const community = client.community(COMMUNITY);
  client.setViewing(community, community.channel(GENERAL));
  client.setViewing(COMMUNITY, GENERAL);
  client.setViewing(community, null);
  client.setViewing(COMMUNITY, undefined);
  assert.deepEqual(raw.calls, [
    ["setViewing", COMMUNITY, GENERAL],
    ["setViewing", COMMUNITY, GENERAL],
    ["setViewing", COMMUNITY, null],
    ["setViewing", COMMUNITY, null],
  ]);
});
