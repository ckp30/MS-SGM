#!/usr/bin/env bash
set -euo pipefail

# Demo gRPC + Protobuf + MS-SGM:
# client (gRPC/protobuf biner) -> server gRPC -> encoder protobuf adapter -> .msgm -> stream_driver
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

echo "[demo] build encoder (protobuf feature) jika perlu..."
cargo build -p ms-sgm-encoder --features protobuf --bin ms-sgm-encode >/dev/null

echo "[demo] pastikan stream_driver ada..."
if [ ! -x "$ROOT/target/release/stream_driver" ] && [ ! -x "$ROOT/target/debug/stream_driver" ]; then
  cargo build --manifest-path crates/ms-sgm-host/Cargo.toml --release --bin stream_driver >/dev/null
fi

echo "[demo] jalankan aplikasi gRPC + MS-SGM..."
python3 examples/protobuf_payment/app.py \
  --message examples/protobuf_payment/payment_request.json \
  --schema examples/protobuf_payment/payment.schema.json \
  --mapping examples/protobuf_payment/payment.circuit.mapping.json \
  --mode circuit-input \
  --out-dir /tmp/opencode/protobuf_payment_grpc \
  --port 50051
