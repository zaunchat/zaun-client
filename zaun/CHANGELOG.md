# Changelog: zaun-client

Changes to the `zaun-client` crate and its JS package. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Before 1.0, a minor version may
break the Rust API. The root `CHANGELOG.md` is simplex-client's.

## [Unreleased]

## [0.4.0] - 2026-12-04

Built on the `registry` branch of zaun-community's protocol and on zaun-registry. This
release breaks Rust code that builds `BotCard`, `bot::Install` or `bot::Update` itself:
each has a new `source` field, and `bot::Update` is no longer `Copy`. JS code keeps working
unchanged.

### Added

- Bot registry checks, the same as the registry's own verifier:
  - JS: `verifyCatalog(bytes, signature, pinnedKeys, { now?, seen? })`,
    `verifyHistory(catalogBytes, signature, pinnedKeys, appId, historyBytes, { now? })`,
    `inspectPackage(bytes)` and `registryKeyId(key)`;
  - Rust: the `registry` module.

  A catalog is checked with the pinned key whose id it names. A report gives `ok`,
  `installable`, the registry id, the `seen` state to store against rollbacks, and the
  verified `catalog` (or `history`). Failures are `{ code, message, hint, severity }`
  errors; the JS functions never reject.
- `installBot(pkg, { source })` and `updateBot(botId, pkg, { source })`, and in Rust
  `Community::install_bot_from` and `update_bot_from`. They send the registry source
  `{ catalog, signature, history? }` that the host verifies offline. Older hosts ignore it.
- `BotCard.source` (`{ kind, registry_id?, registry_name? }`) in the typings.

### Changed

- The protocol dependency moves from zaun-community `debb9d7` to its `registry` branch.
