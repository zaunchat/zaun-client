// The Node build with no relay reachable: it starts, refuses bad calls with their codes,
// saves Zaun's rows with the SimpleX store and starts again from them. Run
// `scripts/build-zaun-js.sh`, then `node --test zaun/tests/js/` (or `bun test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import { Client, SimplexClient } from "zaun-client";

// A relay address on a local port that nothing listens on: every connect is refused.
async function deadRelay() {
  const server = net.createServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  return `smp://jZxOZYTgS4Q3Mp5r4wJW5ruxuQAPb8y5pa4a1DI2l6Y=@127.0.0.1:${port}`;
}

const COMMUNITY = "A".repeat(43); // a well-formed community id no client belongs to
const CHANNEL = "A".repeat(22);

test("a client with no relay reachable refuses bad calls and saves cleanly", async () => {
  const client = await Client.start({
    name: "Node bot",
    key: "node-key",
    relays: [await deadRelay()],
    commandTimeout: 1500,
  });
  assert.ok(client.simplex instanceof SimplexClient, "the SimpleX client underneath");
  assert.equal(client.simplex.user?.name, "Node bot", "start resolves once the store is loaded");
  assert.deepEqual(client.communities(), []);
  assert.deepEqual(client.saved(), []);
  assert.equal(client.community(COMMUNITY), null);
  assert.throws(() => client.community("nope"), (e) => e.code === "bad_argument");

  await assert.rejects(client.join("https://example.com", "Bot"), (e) => e.code === "bad_link");
  await assert.rejects(client.sendMessage(COMMUNITY, CHANNEL, "hi"), (e) => e.code === "unknown_community");
  await assert.rejects(client.command(COMMUNITY, null, "no.such", {}), (e) => e.code === "protocol");
  await assert.rejects(client.command(COMMUNITY, null, "session.hello", {}), (e) => e.code === "protocol");
  await assert.rejects(
    client.command(COMMUNITY, null, "channel.create", { kind: "text" }),
    (e) => e.code === "protocol" && /channel\.create/.test(e.detail),
    "a body that does not fit its command is refused before it is sent",
  );

  await assert.rejects(
    client.joinVoice(COMMUNITY, CHANNEL, {}),
    (e) => e.code === "unsupported",
    "voice needs a browser's WebRTC",
  );

  const bytes = client.save();
  assert.ok(bytes instanceof Uint8Array && bytes.length > 0);
  client.close();
  await assert.rejects(client.leave(COMMUNITY), (e) => e.code === "closed");

  const again = await Client.start({ key: "node-key", snapshot: bytes, relays: [await deadRelay()] });
  assert.equal(again.simplex.user?.name, "Node bot");
  assert.deepEqual(again.communities(), []);
  again.close();
  await assert.rejects(
    Client.start({ key: "wrong-key", snapshot: bytes, relays: [await deadRelay()] }),
    (e) => e.code === "wrong_key",
  );
});
