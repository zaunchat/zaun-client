// Bot registries: a signed catalog, a history file and a `.zbot` package, checked inside the
// WebAssembly module by the registry's own rules (zaun-registry). Each check resolves with a
// plain report, `{ ok, errors: [{ code, message, hint, severity }], … }`, and never rejects:
// a bad signature, a rollback or arguments of the wrong type are all reports.

const CATALOG = {
  ok: false, installable: false, registry_id: null, name: null, profile: null, serial: null,
  issued_at: null, expires: null, expired: false, bots: 0, sha3: null, seen: null, catalog: null,
};
const HISTORY = { ok: false, versions: [], history: null };
const PACKAGE = {
  app_id: null, version: null, world: null, publisher_id: null, created_at: null, manifest: null,
  claimed: null, signed_ok: false, valid: false, sha3: null, header_hash: null,
  manifest_sha3: null, component_size: null, size: 0,
};
const KEY = { ok: false, id: null };

/** The registry checks over `raw` (the module's exports); `ready` loads the module first and
 * `bytesOf` reads a Uint8Array, an ArrayBuffer, another view or a Blob. */
export function registryApi(raw, ready, bytesOf) {
  const failure = (empty, message, hint) => ({
    ...empty,
    errors: [{ code: "E-PARSE", message, hint, severity: "error" }],
  });
  /** Runs one raw check; what throws (a bad argument, a trap) is a report too. */
  async function check(empty, hint, f) {
    try {
      await ready();
      return { ...empty, ...JSON.parse(await f()) };
    } catch (e) {
      return failure(empty, String(e?.message ?? e?.detail ?? e), hint);
    }
  }
  const text = (v) => (typeof v === "string" ? v : new TextDecoder().decode(v));
  const keys = (pinned) => {
    const list = typeof pinned === "string" ? [pinned] : pinned;
    if (!Array.isArray(list) || list.some((k) => typeof k !== "string")) {
      throw new TypeError("pinned keys are base64url public keys: a string or an array of strings");
    }
    return list;
  };
  const seconds = (now) => {
    if (now == null) return Math.floor(Date.now() / 1000);
    return now instanceof Date ? Math.floor(now.getTime() / 1000) : Number(now);
  };
  const seenJson = (seen) => (seen == null ? undefined : JSON.stringify(seen));
  const SIG = "Pass the catalog's bytes, the text of catalog.json.sig and the registry keys you pin.";

  return {
    /** Verifies `catalog.json` (bytes, exactly as served) and its signature (`catalog.json.sig`)
     * against the pinned key whose id the catalog names. `now` is Unix seconds (default: this
     * device's clock); `seen` is the `seen` an earlier success returned for that registry, so a
     * rollback is refused. Store the new `seen` when `ok`. An expired catalog is `ok` but not
     * `installable`. `catalog` is the verified catalog, `null` unless `ok`. */
    verifyCatalog(bytes, signature, pinnedKeys, options) {
      return check(CATALOG, SIG, async () => {
        const { now, seen } = options ?? {};
        return raw.registryVerifyCatalog(
          await bytesOf(bytes), text(signature), keys(pinnedKeys), seconds(now), seenJson(seen),
        );
      });
    },
    /** Verifies `history/<appId>.json` against the hash the verified catalog lists for it.
     * `history` is the verified file, `null` unless `ok`. */
    verifyHistory(catalogBytes, signature, pinnedKeys, appId, historyBytes, options) {
      return check(HISTORY, SIG, async () => {
        const { now } = options ?? {};
        return raw.registryVerifyHistory(
          await bytesOf(catalogBytes), text(signature), keys(pinnedKeys), seconds(now),
          String(appId), await bytesOf(historyBytes),
        );
      });
    },
    /** What a `.zbot` file says, whether its signature verifies (`signed_ok`) and whether it
     * passes the registry's package checks (`valid`). An unsigned or badly signed file's claims
     * are under `claimed`, never at the top level. */
    inspectPackage(bytes) {
      return check(PACKAGE, "Pass the .zbot file's bytes.", async () =>
        raw.registryInspectPackage(await bytesOf(bytes)));
    },
    /** The id of a base64url public key: compare it with a bot card's `source.registry_id`. */
    registryKeyId(key) {
      return check(KEY, "Pass the `key` from the registry's registry.toml.", async () =>
        raw.registryKeyId(String(key)));
    },
  };
}
