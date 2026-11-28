// The Node build with no relay reachable: it starts, refuses bad calls with their codes,
// saves Zaun's rows with the SimpleX store and starts again from them. Run
// `scripts/build-zaun-js.sh`, then `node --test zaun/tests/js/` (or `bun test`).
import { test } from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import { ZaunClient, Client } from "zaun-client";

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
  const zaun = await ZaunClient.start({
    name: "Node bot",
    key: "node-key",
    relays: [await deadRelay()],
    commandTimeout: 1500,
  });
  assert.ok(zaun.simplex instanceof Client, "the SimpleX client underneath");
  assert.equal(zaun.simplex.user?.name, "Node bot", "start resolves once the store is loaded");
  assert.deepEqual(zaun.communities(), []);
  assert.deepEqual(zaun.saved(), []);
  assert.equal(zaun.community(COMMUNITY), null);
  assert.throws(() => zaun.community("nope"), (e) => e.code === "bad_argument");

  await assert.rejects(zaun.join("https://example.com", "Bot"), (e) => e.code === "bad_link");
  await assert.rejects(zaun.sendMessage(COMMUNITY, CHANNEL, "hi"), (e) => e.code === "unknown_community");
  await assert.rejects(zaun.command(COMMUNITY, null, "no.such", {}), (e) => e.code === "protocol");
  await assert.rejects(zaun.command(COMMUNITY, null, "session.hello", {}), (e) => e.code === "protocol");
  await assert.rejects(
    zaun.command(COMMUNITY, null, "channel.create", { kind: "text" }),
    (e) => e.code === "protocol" && /channel\.create/.test(e.detail),
    "a body that does not fit its command is refused before it is sent",
  );

  const bytes = zaun.save();
  assert.ok(bytes instanceof Uint8Array && bytes.length > 0);
  zaun.close();
  await assert.rejects(zaun.leave(COMMUNITY), (e) => e.code === "closed");

  const again = await ZaunClient.start({ key: "node-key", snapshot: bytes, relays: [await deadRelay()] });
  assert.equal(again.simplex.user?.name, "Node bot");
  assert.deepEqual(again.communities(), []);
  again.close();
  await assert.rejects(
    ZaunClient.start({ key: "wrong-key", snapshot: bytes, relays: [await deadRelay()] }),
    (e) => e.code === "wrong_key",
  );
});
