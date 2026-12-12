#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EMP_PREFIX="${EMP_PREFIX:-$HOME/opt/emp}"
PORT="${MS_SGM_PORT:-19420}"
INPUT="${1:-$ROOT/examples/mem_guard.msgm}"

# ensure msgm exists
if [ ! -f "$INPUT" ]; then
  mkdir -p "$ROOT/examples"
  (cd "$ROOT" && cargo run --manifest-path crates/ms-sgm-encoder/Cargo.toml -- mem-guard --value 0xDEADBEEF --output "$INPUT") >/tmp/ms-sgm-encode.log 2>&1
fi

export EMP_PREFIX
export LD_LIBRARY_PATH="$EMP_PREFIX/lib:${LD_LIBRARY_PATH:-}"
cd "$ROOT"
MS_SGM_USE_EMP=1 EMP_PREFIX="$EMP_PREFIX" cargo build --manifest-path crates/ms-sgm-host/Cargo.toml --bin stream_driver >/tmp/ms-sgm-build-emp.log 2>&1

echo "[emp2pc] BOB starting..."
MS_SGM_PARTY=2 MS_SGM_PORT="$PORT" MS_SGM_PEER_IP=127.0.0.1 ./target/debug/stream_driver --input "$INPUT" > /tmp/ms-sgm-bob.log 2>&1 & BPID=$!
sleep 1
echo "[emp2pc] ALICE starting..."
MS_SGM_PARTY=1 MS_SGM_PORT="$PORT" MS_SGM_PEER_IP=127.0.0.1 ./target/debug/stream_driver --input "$INPUT" > /tmp/ms-sgm-alice.log 2>&1
AR=$?
wait $BPID || true
BR=$?

echo "=== ALICE (tail) ==="; tail -n 5 /tmp/ms-sgm-alice.log
echo "=== BOB (tail) ==="; tail -n 5 /tmp/ms-sgm-bob.log
if [ $AR -ne 0 ] || [ $BR -ne 0 ]; then
  echo "[emp2pc] FAIL alice=$AR bob=$BR"; exit 1; fi
if grep -q "no match" /tmp/ms-sgm-alice.log /tmp/ms-sgm-bob.log; then
  echo "[emp2pc] FAIL: no-match detected"; exit 1; fi
echo "[emp2pc] PASS"
