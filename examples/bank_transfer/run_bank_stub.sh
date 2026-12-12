#!/usr/bin/env bash
set -euo pipefail

# Contoh kasus nyata (demo): transaksi bank diproses lewat pipeline MS-SGM (mode stub).
# - Encode transaksi JSON -> bytecode .msgm (64KB blocks)
# - Jalankan stream_driver (buffer 64KB dipakai ulang / O(1))

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

echo "== Kasus: Transfer Bank (demo MS-SGM) =="
echo "Input transaksi: examples/bank_transfer/transaction.json"
python3 -m json.tool examples/bank_transfer/transaction.json | sed -n '1,40p'
echo

echo "== Encode transaksi -> bytecode .msgm =="
python3 examples/bank_transfer/encode_transaction.py \
  --input examples/bank_transfer/transaction.json \
  --output examples/bank_transfer/transaction.msgm
echo

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo tidak ditemukan. Install Rust (rustup) lalu jalankan lagi." >&2
  exit 2
fi

echo "== Build host (stub) =="
MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml

echo
echo "== Proses transaksi lewat MS-SGM (stub, 1 blok 64KB, O(1)) =="
MS_SGM_PARTY=1 MS_SGM_PORT=12345 \
  ./target/release/stream_driver --input examples/bank_transfer/transaction.msgm

echo
echo "Selesai. (Mode stub: plumbing/flow; bukan kripto EMP nyata.)"
