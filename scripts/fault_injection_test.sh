#!/usr/bin/env bash
set -euo pipefail

# Acceptance Criterion #3 (ARC-MSSGM-2026-001):
# Malicious fault injection.
# Expected: flipping 1 random bit in a TCP streaming packet triggers automatic
# fail-stop within < 1 ms, with no leakage of original data bits.
#
# This is a harness template. It requires:
# - a running ALICE (garbler) and BOB (evaluator) pair
# - a MITM/proxy that flips 1 bit in-flight (e.g. tc netem + custom proxy, or socat+python)
# - timing capture around the failure path

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cat <<'EOF'
[Fault Injection Test Plan]

1. Start evaluator (BOB) on port 9000:
     MS_SGM_PARTY=2 MS_SGM_PORT=9000 ./target/release/ms-sgm-host

2. Start a bit-flip MITM proxy on port 9001 -> 9000 that flips 1 random bit in
   the first data frame (see tests/fault_proxy.py template).

3. Start garbler (ALICE) pointed at proxy:
     MS_SGM_PARTY=1 MS_SGM_PORT=9001 MS_SGM_PEER_IP=127.0.0.1 ./target/release/ms-sgm-host

4. Observe:
   - Process exits non-zero with "FAIL-STOP".
   - No plaintext/output file is produced.
   - Failure is detected within < 1 ms of the corrupted block (measure with
     monotonic timestamps around evaluate_block).

5. Confirm buffer wipe: run under gdb/asan and verify no sensitive bytes remain
   after fail-stop (pairs with Criterion #2).

Automate this harness once the real EMP streaming backend is wired in.
EOF
