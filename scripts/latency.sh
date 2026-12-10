#!/usr/bin/env bash
# Runs the latency harness (zaun/tests/live_latency.rs) against a fresh local smp-server inside
# a private network namespace whose loopback delays every packet by DELAY_MS (default 25, so a
# round trip to the relay costs 50 ms, as to a relay nearby). Nothing reaches a public relay.
#
#   SMP_SERVER_BIN=/path/to/smp-server scripts/latency.sh [DELAY_MS]
#
# LATENCY_BIN runs a test binary built already (the namespace has no network to build in);
# LATENCY_TEST names one test to run;
# ZAUN_LATENCY_N sets the samples per scenario; ZAUN_LATENCY_REPORT appends the rows to a file.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -z "${LATENCY_NETNS:-}" ]; then
  if [ -z "${LATENCY_BIN:-}" ]; then
    LATENCY_BIN=$(cargo test --release -p zaun-client --test live_latency --no-run 2>&1 |
      sed -n 's/.*Executable tests\/live_latency.rs (\(.*\))$/\1/p' | tail -1)
    [ -n "$LATENCY_BIN" ] || { echo "latency: could not build the harness" >&2; exit 1; }
  fi
  export LATENCY_BIN
  exec unshare -rn env LATENCY_NETNS=1 "$0" "$@"
fi

DELAY=${1:-25}
SMP=${SMP_SERVER_BIN:?set SMP_SERVER_BIN to an official smp-server binary}
[ -x "$SMP" ] || { echo "latency: $SMP is not executable" >&2; exit 1; }
command -v tc >/dev/null || { echo "latency: tc (iproute2) is needed" >&2; exit 1; }

ip link set lo up
if [ "$DELAY" != 0 ]; then tc qdisc add dev lo root netem delay "${DELAY}ms"; fi
# QUICKACK=1: no delayed ACKs on the loopback, to tell a relay's Nagle waits from the rest.
if [ -n "${QUICKACK:-}" ]; then
  ip route replace local 127.0.0.0/8 dev lo table local quickack 1
  ip route replace local 127.0.0.1 dev lo table local proto kernel scope host src 127.0.0.1 quickack 1
fi
dir=$(mktemp -d)
trap 'kill "$(cat "$dir/pid" 2>/dev/null)" 2>/dev/null || true; rm -rf "$dir"' EXIT
export SMP_SERVER_CFG_PATH="$dir/cfg" SMP_SERVER_LOG_PATH="$dir/log"
"$SMP" init --ip 127.0.0.1 --no-password --disable-web -y >"$dir/init.log"
sed -i 's/^port = .*/port = 15251/' "$dir/cfg/smp-server.ini"
"$SMP" start >"$dir/run.log" 2>&1 &
echo $! >"$dir/pid"
for _ in $(seq 1 120); do
  (exec 3<>/dev/tcp/127.0.0.1/15251) 2>/dev/null && break
  sleep 0.5
done
export ZAUN_LIVE_SMP="smp://$(tr -d '[:space:]' <"$dir/cfg/fingerprint")@127.0.0.1:15251"
echo "latency: one-way delay ${DELAY} ms on the loopback" >&2
# LATENCY_TEST runs one test of the file (what_members_feel, a_busy_channel); else both.
"$LATENCY_BIN" ${LATENCY_TEST:+--exact "$LATENCY_TEST"} --ignored --nocapture --test-threads 1
