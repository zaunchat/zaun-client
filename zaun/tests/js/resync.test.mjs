// RESYNC_REQUIRED on a channel: the raw client's `resync` becomes `channelResync` with the
// channel, so the app pages its history again (`node --test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client } = api;

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);

function fakeRaw() {
  const handlers = {};
  return {
    handlers,
    on(name, f) {
      handlers[name] = f;
    },
    off() {},
    community: () => ({ me: "M".repeat(22), is_owner: false, channels: {}, roles: {}, commands: {}, bots: {}, members: {}, presences: {} }),
  };
}

test("a channel resync becomes channelResync with the channel", () => {
  const raw = fakeRaw();
  const client = new Client(raw);
  const seen = [];
  client.on("channelResync", (channel) => seen.push([channel.community.id, channel.id]));
  raw.handlers.resync({ community: COMMUNITY, channel: CHANNEL });
  assert.deepEqual(seen, [[COMMUNITY, CHANNEL]]);
});
