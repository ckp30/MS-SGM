#!/usr/bin/env bash
set -euo pipefail

# Contoh menjalankan pihak ALICE (garbler) untuk mode EMP nyata (2PC).
# Prasyarat: build dengan MS_SGM_USE_EMP=1 dan EMP terpasang, sirkuit nyata tersedia.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${BIN:-$ROOT/target/release/stream_driver}"
PORT="${MS_SGM_PORT:-9000}"
PEER_IP="${MS_SGM_PEER_IP:-127.0.0.1}"   # ganti dengan IP BOB
INPUT="${1:-$ROOT/examples/sample_8blocks.msgm}"

if [[ ! -x "$BIN" ]]; then
  echo "Binary tidak ditemukan: $BIN" >&2
  echo "Build dulu: MS_SGM_USE_EMP=1 EMP_PREFIX=/path/ke/emp make -C $ROOT build-emp" >&2
  exit 2
fi

echo "== ALICE (garbler) =="
echo "peer=$PEER_IP port=$PORT input=$INPUT"
echo

export MS_SGM_PARTY=1
export MS_SGM_PORT="$PORT"
export MS_SGM_PEER_IP="$PEER_IP"

exec "$BIN" --input "$INPUT"
