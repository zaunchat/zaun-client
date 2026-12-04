// Bot registries in the Node build: catalogs, history files and packages checked by the
// registry's own rules, with the demo registry's dev keys (tests/fixtures/registry). Run
// `scripts/build-zaun-js.sh`, then `node --test zaun/tests/js/*.test.mjs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { verifyCatalog, verifyHistory, inspectPackage, registryKeyId } from "zaun-client";

const fixture = (name) => readFileSync(new URL(`../fixtures/registry/${name}`, import.meta.url));
const keyOf = (name) => /^key = "([^"]+)"$/m.exec(fixture(name).toString())[1];
const idOf = (name) => /^id = "([^"]+)"$/m.exec(fixture(name).toString())[1];

const CATALOG = fixture("catalog.json");
const SIG = fixture("catalog.json.sig").toString();
const OFFICIAL = keyOf("dev-official-registry.pub");
const COMMUNITY = keyOf("dev-community-registry.pub");
const ISSUED = JSON.parse(CATALOG).issued_at;
const NOW = ISSUED + 60;
const APP = "org.zaun.examples.music";
const HISTORY = fixture(`history/${APP}.json`);
const codes = (r) => r.errors.map((e) => e.code);

test("a catalog verifies under the pinned key it names, and carries the verified catalog", async () => {
  const r = await verifyCatalog(CATALOG, SIG, [COMMUNITY, OFFICIAL], { now: NOW });
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.equal(r.installable, true);
  assert.equal(r.registry_id, idOf("dev-official-registry.pub"));
  assert.equal((await registryKeyId(OFFICIAL)).id, r.registry_id);
  assert.equal(r.catalog.bots[0].app_id, APP);
  assert.equal(r.bots, 1);
  assert.deepEqual(Object.keys(r.seen), ["serial", "sha3"]);
});

test("a catalog the pinned keys did not sign, a changed byte and a rollback are refused", async () => {
  const other = await verifyCatalog(CATALOG, SIG, COMMUNITY, { now: NOW });
  assert.deepEqual(codes(other), ["E-CATALOG-SIGNATURE"]);
  assert.equal(other.catalog, null);
  const changed = Uint8Array.from(CATALOG);
  changed[changed.length - 2] ^= 1;
  assert.deepEqual(codes(await verifyCatalog(changed, SIG, [OFFICIAL], { now: NOW })), ["E-CATALOG-SIGNATURE"]);
  const { seen } = await verifyCatalog(CATALOG, SIG, [OFFICIAL], { now: NOW });
  const later = { ...seen, serial: seen.serial + 1 };
  assert.deepEqual(codes(await verifyCatalog(CATALOG, SIG, [OFFICIAL], { now: NOW, seen: later })), ["E-CATALOG-SERIAL"]);
  assert.equal((await verifyCatalog(CATALOG, SIG, [OFFICIAL], { now: NOW, seen })).ok, true, "the same catalog again");
});

test("an expired catalog is shown but not installable", async () => {
  const expires = JSON.parse(CATALOG).expires;
  const r = await verifyCatalog(CATALOG, SIG, [OFFICIAL], { now: new Date((expires + 1) * 1000) });
  assert.equal(r.ok, true);
  assert.equal(r.installable, false);
  assert.equal(r.expired, true);
  assert.deepEqual(codes(r), ["E-CATALOG-EXPIRED"]);
});

test("a history file is trusted only through the verified catalog", async () => {
  const r = await verifyHistory(CATALOG, SIG, [OFFICIAL], APP, HISTORY, { now: NOW });
  assert.equal(r.ok, true, JSON.stringify(r.errors));
  assert.deepEqual(r.versions, ["0.1.0"]);
  assert.equal(r.history.releases[0].sha3, JSON.parse(CATALOG).bots[0].latest.stable.sha3);
  const changed = Uint8Array.from(HISTORY);
  changed[10] ^= 1;
  const bad = await verifyHistory(CATALOG, SIG, [OFFICIAL], APP, changed, { now: NOW });
  assert.deepEqual(codes(bad), ["E-HISTORY-HASH"]);
  assert.equal(bad.history, null);
});

test("inspectPackage reports what is wrong with a file and never throws", async () => {
  const r = await inspectPackage(new TextEncoder().encode("not a package"));
  assert.equal(r.valid, false);
  assert.equal(r.signed_ok, false);
  assert.equal(r.app_id, null);
  assert.equal(r.size, 13);
  assert.deepEqual(codes(r), ["E-PACKAGE"]);
  assert.ok(Array.isArray((await verifyCatalog(CATALOG, SIG, [OFFICIAL], null)).errors), "null options");
  const bad = await verifyCatalog(CATALOG, SIG, ["not a key"], { now: NOW });
  assert.deepEqual(codes(bad), ["E-KEY-FILE"]);
  assert.deepEqual(codes(await registryKeyId("nope")), ["E-KEY-FILE"]);
});
