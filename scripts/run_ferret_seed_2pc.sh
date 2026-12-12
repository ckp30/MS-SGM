#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EMP_PREFIX="${EMP_PREFIX:-$HOME/opt/emp}"
PORT="${MS_SGM_PORT:-19510}"
SEED_HEX="${MS_SGM_OT_SEED_HEX:-00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff}"
BIN="/tmp/ms-sgm-ferret-seed-test"

echo "[ferret] building..."
g++ -std=c++20 -O2 -I"$EMP_PREFIX/include" -I"$EMP_PREFIX/include/emp-tool" \
  -L"$EMP_PREFIX/lib" "$ROOT/tests/ferret_seed_test.cpp" \
  -lemp-tool -lcrypto -lssl -lgmp -pthread -march=native -maes -mpclmul -msse4.2 \
  -o "$BIN"

export LD_LIBRARY_PATH="$EMP_PREFIX/lib:${LD_LIBRARY_PATH:-}"
echo "[ferret] starting BOB (party=2) on port $PORT ..."
"$BIN" 2 "$PORT" 127.0.0.1 "$SEED_HEX" > /tmp/ms-sgm-ferret-bob.log 2>&1 & BPID=$!
sleep 1
echo "[ferret] starting ALICE (party=1) ..."
"$BIN" 1 "$PORT" 127.0.0.1 "$SEED_HEX" > /tmp/ms-sgm-ferret-alice.log 2>&1
AR=$?
wait $BPID || true
BR=$?

echo "=== ALICE ==="; tail -n 10 /tmp/ms-sgm-ferret-alice.log
echo "=== BOB ==="; tail -n 10 /tmp/ms-sgm-ferret-bob.log
if grep -q "OK party=1" /tmp/ms-sgm-ferret-alice.log && grep -q "OK party=2" /tmp/ms-sgm-ferret-bob.log; then
  echo "[ferret] PASS: Ferret COT seed integration OK (real EMP OT)"
  exit 0
fi
echo "[ferret] FAIL (alice=$AR bob=$BR)"
exit 1
