#!/usr/bin/env bash
# Runs examples/send_bench (a host's fan-out) against a fresh local smp-server inside a private
# network namespace, so nothing reaches a public relay.
#
#   cargo build --release --example send_bench
#   SMP_SERVER_BIN=/path/to/smp-server scripts/send-bench.sh [N] [M] [-- wrapper...]
#
# N friends (default 100), M messages to each (default 10; keep M under the relay's queue
# quota of 128, as the friends are offline while the host sends). BENCH_MODE=online keeps the
# friends online in a process of their own and times fan-outs both ways and ping-pong rounds.
# BENCH_BIN overrides the binary; words after `--` wrap it (for example `perf record -g`; the
# host prints its pid, as the friends' process runs the same binary).
set -euo pipefail
cd "$(dirname "$0")/.."

if [ -z "${SEND_BENCH_NETNS:-}" ]; then
  exec unshare -rn env SEND_BENCH_NETNS=1 "$0" "$@"
fi

N=${1:-100}
M=${2:-10}
shift $(( $# < 2 ? $# : 2 ))
[ "${1:-}" = "--" ] && shift
BIN=${BENCH_BIN:-${CARGO_TARGET_DIR:-target}/release/examples/send_bench}
SMP=${SMP_SERVER_BIN:?set SMP_SERVER_BIN to an official smp-server binary}

ip link set lo up
dir=$(mktemp -d)
trap 'kill "$(cat "$dir/pid" 2>/dev/null)" 2>/dev/null || true; rm -rf "$dir"' EXIT
export SMP_SERVER_CFG_PATH="$dir/cfg" SMP_SERVER_LOG_PATH="$dir/log"
"$SMP" init --ip 127.0.0.1 --no-password --disable-web -y >"$dir/init.log"
sed -i 's/^port = .*/port = 15240/' "$dir/cfg/smp-server.ini"
"$SMP" start >"$dir/run.log" 2>&1 &
echo $! >"$dir/pid"
for _ in $(seq 1 60); do
  (exec 3<>/dev/tcp/127.0.0.1/15240) 2>/dev/null && break
  sleep 0.5
done
export SIMPLEX_TEST_SMP="smp://$(tr -d '[:space:]' <"$dir/cfg/fingerprint")@127.0.0.1:15240"
BENCH_N=$N BENCH_M=$M BENCH_RELAY_PID=$(cat "$dir/pid") "$@" "$BIN"
