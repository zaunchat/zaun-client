#!/usr/bin/env bash
# Runs the bad-network soak (zaun/tests/live_soak.rs) against a fresh local smp-server inside a
# private network namespace, where the test drives `tc netem` on the loopback: loss, delay,
# reordering and outages touch nothing outside it, and nothing reaches a public relay.
#
#   SMP_SERVER_BIN=/path/to/smp-server scripts/flaky-net.sh [SECS]
#
# SECS (default 360) stretches the schedule. SOAK_BIN runs a test binary built already (the
# build needs the network, the namespace has none); SOAK_REPORT appends the summary to a file.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -z "${FLAKY_NET_NETNS:-}" ]; then
  if [ -z "${SOAK_BIN:-}" ]; then
    SOAK_BIN=$(cargo test -p zaun-client --test live_soak --no-run 2>&1 |
      sed -n 's/.*Executable tests\/live_soak.rs (\(.*\))$/\1/p' | tail -1)
    [ -n "$SOAK_BIN" ] || { echo "flaky-net: could not build the soak" >&2; exit 1; }
  fi
  export SOAK_BIN
  exec unshare -rn env FLAKY_NET_NETNS=1 "$0" "$@"
fi

SECS=${1:-360}
SMP=${SMP_SERVER_BIN:?set SMP_SERVER_BIN to an official smp-server binary}
[ -x "$SMP" ] || { echo "flaky-net: $SMP is not executable" >&2; exit 1; }
command -v tc >/dev/null || { echo "flaky-net: tc (iproute2) is needed" >&2; exit 1; }

ip link set lo up
dir=$(mktemp -d)
trap 'tc qdisc del dev lo root 2>/dev/null || true; kill "$(cat "$dir/pid" 2>/dev/null)" 2>/dev/null || true; rm -rf "$dir"' EXIT
export SMP_SERVER_CFG_PATH="$dir/cfg" SMP_SERVER_LOG_PATH="$dir/log"
"$SMP" init --ip 127.0.0.1 --no-password --disable-web -y >"$dir/init.log"
sed -i 's/^port = .*/port = 15250/' "$dir/cfg/smp-server.ini"
"$SMP" start >"$dir/run.log" 2>&1 &
echo $! >"$dir/pid"
for _ in $(seq 1 60); do
  (exec 3<>/dev/tcp/127.0.0.1/15250) 2>/dev/null && break
  sleep 0.5
done
export ZAUN_LIVE_SMP="smp://$(tr -d '[:space:]' <"$dir/cfg/fingerprint")@127.0.0.1:15250"
export ZAUN_SOAK_NETNS=1 ZAUN_SOAK_SECS=$SECS
"$SOAK_BIN" --ignored --nocapture --test-threads 1
