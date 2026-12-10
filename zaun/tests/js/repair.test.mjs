// A community's connection in JS: the SDK says it reports and repairs connection problems,
// a community without a connection has no details, and repairing one is refused with its code.
// Run `scripts/build-zaun-js.sh` first.
import { test } from "node:test";
import assert from "node:assert/strict";
import net from "node:net";
import { Client, ZaunError } from "zaun-client";

async function deadRelay() {
  const server = net.createServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  return `smp://jZxOZYTgS4Q3Mp5r4wJW5ruxuQAPb8y5pa4a1DI2l6Y=@127.0.0.1:${port}`;
}

const COMMUNITY = "A".repeat(43);

test("connection repair: details of a stranger are null and its repair is refused", async () => {
  const client = await Client.start({ name: "Node", key: "repair-key", relays: [await deadRelay()] });
  assert.equal(client.connectionRepair, true);
  const stranger = client.community(COMMUNITY);
  assert.equal(stranger.connectionDetails(), null);
  await assert.rejects(stranger.repairConnection(), (e) => e instanceof ZaunError && e.code === "unknown_community");
  assert.throws(() => client.raw.connectionDetails("nope"), (e) => e.code === "bad_argument");
  await client.close();
});
