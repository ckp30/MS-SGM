#!/usr/bin/env bash
set -euo pipefail

# Contoh uji injeksi fault lewat TCP proxy (untuk mode 2PC nyata / uji jaringan).
# Ini mensimulasikan adversary yang mem-flip 1 bit pada paket stream.
#
# Topologi:
#   ALICE --(9001)--> fault_proxy --(9000)--> BOB
#
# Catatan: untuk mode stub saat ini, bridge tidak membuka socket jaringan;
# uji ini relevan saat transport/EMP jaringan nyata diaktifkan.

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT_BOB="${PORT_BOB:-9000}"
PORT_PROXY="${PORT_PROXY:-9001}"
OFFSET="${OFFSET:-128}"

echo "== Fault injection TCP proxy =="
echo "Proxy listen : 127.0.0.1:$PORT_PROXY"
echo "Forward to   : 127.0.0.1:$PORT_BOB"
echo "Flip offset  : byte $OFFSET (1 bit)"
echo
echo "Langkah manual:"
echo "  1) Jalankan BOB pada port $PORT_BOB"
echo "     MS_SGM_PARTY=2 MS_SGM_PORT=$PORT_BOB $ROOT/target/release/stream_driver --input $ROOT/examples/sample_8blocks.msgm"
echo "  2) Jalankan proxy ini (terminal ini)"
echo "  3) Jalankan ALICE ke proxy port $PORT_PROXY"
echo "     MS_SGM_PARTY=1 MS_SGM_PORT=$PORT_PROXY MS_SGM_PEER_IP=127.0.0.1 $ROOT/target/release/stream_driver --input $ROOT/examples/sample_8blocks.msgm"
echo
echo "Menjalankan proxy..."
exec python3 "$ROOT/tests/fault_proxy.py" --listen "$PORT_PROXY" --target "127.0.0.1:$PORT_BOB" --flip-offset "$OFFSET"
