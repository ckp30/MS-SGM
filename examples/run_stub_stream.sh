#!/usr/bin/env bash
set -euo pipefail

# Contoh uji aliran bytecode 64KB lewat host Rust (stream_driver).
# Mode stub (tanpa EMP kripto nyata). Membutuhkan Rust/cargo.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo tidak ditemukan. Install Rust toolchain dulu (https://rustup.rs)." >&2
  exit 2
fi

echo "== Build (stub) =="
MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml

echo
echo "== Jalankan stream_driver dengan sample bytecode (.msgm) =="
MS_SGM_PARTY=1 MS_SGM_PORT=9000 \
  ./target/release/stream_driver --input examples/sample_8blocks.msgm

echo
echo "== (Opsional) Generate N blok untuk uji O(1) =="
echo "Contoh: MS_SGM_PARTY=1 ./target/release/stream_driver --blocks 100000"
