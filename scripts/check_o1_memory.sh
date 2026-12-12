#!/usr/bin/env bash
set -euo pipefail

# Acceptance Criterion #1 (ARC-MSSGM-2026-001):
# O(1) memory footprint under streaming load.
# Expected: massif peak/heap graph remains flat when workload scales 1MB -> 100GB.
#
# NOTE: A full 100GB streaming run requires the real Layer-1 bytecode feeder and
# EMP backend. This script provides the reproducible massif harness; plug the
# streaming workload command via MS_SGM_WORKLOAD_CMD.

for cmd in valgrind ms_print; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "[o1] error: '$cmd' not found. Install valgrind (e.g. 'sudo pacman -S valgrind' on Arch) and retry." >&2
    exit 127
  fi
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/target/release/ms-sgm-host"
OUT_DIR="$ROOT/target/audit"
mkdir -p "$OUT_DIR"

echo "[o1] building release binary..."
cargo build --release --manifest-path "$ROOT/crates/ms-sgm-host/Cargo.toml" >/dev/null

# Default workload: run the host once (smoke). Replace with a streaming driver
# that feeds N blocks (e.g. 1MB, 1GB, 100GB equivalent) while reusing the same
# 64KB buffer. The peak should remain ~constant.
WORKLOAD_CMD=${MS_SGM_WORKLOAD_CMD:-"$BIN"}

echo "[o1] running massif..."
valgrind --tool=massif \
  --massif-out-file="$OUT_DIR/massif.out.ms-sgm" \
  --stacks=yes \
  $WORKLOAD_CMD || true

echo "[o1] massif summary (peak should be flat across larger workloads):"
ms_print "$OUT_DIR/massif.out.ms-sgm" > "$OUT_DIR/massif.txt"
head -n 60 "$OUT_DIR/massif.txt"
echo "[o1] full report: $OUT_DIR/massif.txt"

echo
echo "[o1] To validate O(1), re-run with scaled workloads, e.g.:"
echo "  MS_SGM_WORKLOAD_CMD='./target/release/stream_driver --blocks 16384'   bash scripts/check_o1_memory.sh   # ~1GB"
echo "  MS_SGM_WORKLOAD_CMD='./target/release/stream_driver --blocks 1638400' bash scripts/check_o1_memory.sh # ~100GB"
echo "Compare massif peaks: they must remain constant (O(1))."
