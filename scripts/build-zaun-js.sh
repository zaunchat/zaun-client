#!/usr/bin/env bash
# Builds zaun-client's JS packages: zaun/pkg/web (browsers, bundlers) and zaun/pkg/node
# (Node.js 22+ and Bun). One WebAssembly module holds zaun-client and the SimpleX client it
# runs on. Needs the wasm32-unknown-unknown target and wasm-bindgen-cli 0.2.130 on PATH (the
# flake's dev shell has both), and uses binaryen's wasm-opt when it is there.
set -euo pipefail
cd "$(dirname "$0")/.."

# The crate is an rlib (sccache can cache it); the module is the one build of it as a cdylib.
cargo rustc -p zaun-client --lib --crate-type cdylib --profile wasm-release --target wasm32-unknown-unknown
wasm="${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/wasm-release/zaun_client.wasm"

out=zaun/pkg
rm -rf "$out/web" "$out/node"
wasm-bindgen --target web --out-dir "$out/web" "$wasm"
wasm-bindgen --target nodejs --out-dir "$out/node" "$wasm"
# wasm-bindgen copies JS snippets as written (ES modules); the Node build is CommonJS, so its
# copy of zaun/js/voice.js exports through module.exports instead.
for f in "$out"/node/snippets/*/js/voice.js; do
  names=$(sed -n 's/^export \(async \)\{0,1\}\(function\|class\) \([A-Za-z_]*\).*/\3/p' "$f" | paste -sd, -)
  sed -i 's/^export \(async \)\{0,1\}\(function\|class\) /\1\2 /' "$f"
  echo "module.exports = { $names };" >> "$f"
done
if command -v wasm-opt > /dev/null; then
  for dir in "$out/web" "$out/node"; do
    wasm-opt -O3 "$dir/zaun_client_bg.wasm" -o "$dir/zaun_client_bg.wasm"
  done
elif [ -n "${REQUIRE_WASM_OPT:-}" ]; then
  echo "wasm-opt not found; install binaryen" >&2
  exit 1
else
  echo "warning: wasm-opt not found, so the packages are not optimised; install binaryen" >&2
fi
echo '{ "type": "module" }' > "$out/web/package.json"
echo '{ "type": "commonjs" }' > "$out/node/package.json"
echo "built $out/web and $out/node"
