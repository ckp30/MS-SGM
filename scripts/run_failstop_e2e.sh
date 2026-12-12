#!/usr/bin/env bash
set -euo pipefail

# End-to-end fail-stop harness (bridge-level, no EMP/Rust required).
# Demonstrates: injected fault -> MAC invalid -> fail-stop -> buffer wiped.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="/tmp/ms-sgm-failstop"

echo "[e2e] building fail-stop harness..."
g++ -std=c++20 -O2 -I"$ROOT/cpp/include" \
  "$ROOT/tests/failstop_harness.cpp" "$ROOT/cpp/src/ms_sgm_bridge.cpp" \
  -o "$BIN"

echo
echo "[e2e] case 1: normal run (no fault) ..."
"$BIN" 5
echo "[e2e] case 1: PASS"

echo
echo "[e2e] case 2: injected fault at block 3 (expect fail-stop + wipe) ..."
MS_SGM_INJECT_FAULT_AT_BLOCK=3 "$BIN" 10
echo "[e2e] case 2: PASS (fail-stop triggered, buffer wiped)"

echo
echo "[e2e] ALL PASS"
