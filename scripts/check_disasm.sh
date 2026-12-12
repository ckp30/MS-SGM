#!/usr/bin/env bash
set -euo pipefail

# Acceptance Criterion #2 (ARC-MSSGM-2026-001):
# Verify that the explicit zeroization in wipe_in_place survives optimization.
# Expected: a physical zeroing instruction (vpxor/pxor/xorps on x86, eor/movi on ARM).

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="$ROOT/target/release/ms-sgm-host"

echo "[disasm] building release binary..."
cargo build --release --manifest-path "$ROOT/crates/ms-sgm-host/Cargo.toml" >/dev/null

if [[ ! -f "$BIN" ]]; then
  echo "[disasm] ERROR: binary not found at $BIN" >&2
  exit 2
fi

echo "[disasm] dumping symbol: ms_sgm_host::memory::StreamingWireBuffer::wipe_in_place"
# Extract the function body. The symbol is mangled; use demangling and a window.
objdump -d --demangle "$BIN" \
  | awk '/wipe_in_place/ {show=1} show {print} /^$/ && show {shown++; if (shown>1) exit}' \
  | tee /tmp/ms-sgm-wipe-disasm.txt

echo
echo "[disasm] scanning for zeroing instructions..."
if grep -E '\b(vpxor|pxor|xorps|xorl|eor|movi)\b' /tmp/ms-sgm-wipe-disasm.txt; then
  echo "[disasm] PASS: physical zeroing instruction present."
else
  echo "[disasm] FAIL: no obvious zeroing instruction found. Inspect /tmp/ms-sgm-wipe-disasm.txt manually." >&2
  exit 1
fi
