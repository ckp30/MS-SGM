#!/usr/bin/env bash
set -euo pipefail

# Contoh menjalankan pihak BOB (evaluator) untuk mode EMP nyata (2PC).
# Prasyarat: build dengan MS_SGM_USE_EMP=1 dan EMP terpasang, sirkuit nyata tersedia.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${BIN:-$ROOT/target/release/stream_driver}"
PORT="${MS_SGM_PORT:-9000}"
INPUT="${1:-$ROOT/examples/sample_8blocks.msgm}"

if [[ ! -x "$BIN" ]]; then
  echo "Binary tidak ditemukan: $BIN" >&2
  echo "Build dulu: MS_SGM_USE_EMP=1 EMP_PREFIX=/path/ke/emp make -C $ROOT build-emp" >&2
  exit 2
fi

echo "== BOB (evaluator) =="
echo "port=$PORT input=$INPUT"
echo "Pastikan ALICE terhubung ke IP/port ini."
echo

export MS_SGM_PARTY=2
export MS_SGM_PORT="$PORT"
export MS_SGM_PEER_IP="${MS_SGM_PEER_IP:-0.0.0.0}"

exec "$BIN" --input "$INPUT"
