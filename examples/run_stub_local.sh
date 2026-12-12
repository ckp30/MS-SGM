#!/usr/bin/env bash
set -euo pipefail

# Contoh uji "nyata" end-to-end alur fail-stop (mode stub, tanpa Rust/EMP).
# Yang diuji: aliran blok 64KB -> evaluasi -> fault terdeteksi -> FAIL-STOP -> buffer di-wipe.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

echo "== MS-SGM example: stub end-to-end fail-stop =="
echo "Root: $ROOT"
echo

echo "[1/3] Build harness (g++)..."
g++ -std=c++20 -O2 -I"$ROOT/cpp/include" \
  "$ROOT/tests/failstop_harness.cpp" "$ROOT/cpp/src/ms_sgm_bridge.cpp" \
  -o /tmp/ms-sgm-failstop

echo
echo "[2/3] Jalur normal (5 blok, buffer 64KB yang sama)..."
/tmp/ms-sgm-failstop 5

echo
echo "[3/3] Injeksi fault (bit/tamper simulasi) pada blok #3 -> harus FAIL-STOP..."
MS_SGM_INJECT_FAULT_AT_BLOCK=3 /tmp/ms-sgm-failstop 10

echo
echo "Selesai. Fail-stop terpicu dan buffer di-wipe (lihat output di atas)."
