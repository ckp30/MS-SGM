#!/usr/bin/env bash
set -euo pipefail

# Contoh nyata (mode EMP/ag2pc) - BOB (evaluator, party=2).
# Prasyarat: build EMP (MS_SGM_USE_EMP=1), EMP v0.3.x terpasang, circuit Bristol valid.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

PORT="${MS_SGM_PORT:-12345}"
PEER_IP="${MS_SGM_PEER_IP:-127.0.0.1}"
OT_PORT="${MS_SGM_OT_PORT:-12445}"
INPUT="${1:-examples/bank_transfer/transaction.msgm}"

echo "== BOB (party=2) - transaksi bank via MS-SGM (EMP) =="
echo "peer=$PEER_IP emp_port=$PORT ot_port=$OT_PORT input=$INPUT"

MS_SGM_PARTY=2 MS_SGM_PORT="$PORT" MS_SGM_PEER_IP="$PEER_IP" \
  ./target/release/stream_driver --input "$INPUT" \
  --ot-seed-exchange --ot-port "$OT_PORT" --transport tcp
