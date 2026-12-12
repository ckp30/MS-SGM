#!/usr/bin/env bash
set -euo pipefail

# Demo seed exchange end-to-end (SilentOT session seed) + proses transaksi (stub).
# Menjalankan ALICE (listen) dan BOB (connect) lokal.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo tidak ditemukan. Install Rust (rustup) dulu." >&2
  exit 2
fi

echo "== Build host (stub) =="
MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml

echo
echo "== Jalankan 2 pihak (seed exchange + evaluasi blok) =="
# ALICE (party 1) listen dulu
MS_SGM_PARTY=1 MS_SGM_PORT=12345 MS_SGM_PEER_IP=127.0.0.1 \
  ./target/release/stream_driver --input examples/bank_transfer/transaction.msgm \
  --ot-seed-exchange --ot-port 12445 --transport tcp &
ALICE_PID=$!

sleep 0.5

# BOB (party 2) connect
MS_SGM_PARTY=2 MS_SGM_PORT=12345 MS_SGM_PEER_IP=127.0.0.1 \
  ./target/release/stream_driver --input examples/bank_transfer/transaction.msgm \
  --ot-seed-exchange --ot-port 12445 --transport tcp &
BOB_PID=$!

wait $ALICE_PID || true
wait $BOB_PID || true

echo
echo "Selesai. Cek log: harus ada 'OT seed exchanged' dan bridge init 'seed=present(32B)'."
