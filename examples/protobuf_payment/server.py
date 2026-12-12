#!/usr/bin/env python3
"""gRPC server (demo) untuk PaymentAuthorization.

Menerima PaymentRequest (protobuf biner via gRPC/HTTP2) lalu:
  1) decode protobuf -> dict
  2) materialize ke JSON
  3) encode lewat adapter protobuf MS-SGM -> .msgm + manifest
  4) proses .msgm lewat stream_driver
  5) kembalikan PaymentReceipt (protobuf biner)

Jalankan:
  python3 examples/protobuf_payment/server.py --port 50051
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
from pathlib import Path

from grpc_lite import serve_unary
from proto_codec import decode_payment_request, encode_payment_receipt, grpc_frame, grpc_unframe

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]


def find_encoder() -> Path:
    for c in [REPO / "target/debug/ms-sgm-encode", REPO / "target/release/ms-sgm-encode"]:
        if c.exists() and os.access(c, os.X_OK):
            return c
    raise FileNotFoundError("ms-sgm-encode tidak ditemukan. Build: cargo build -p ms-sgm-encoder --features protobuf --bin ms-sgm-encode")


def find_driver() -> Path:
    for c in [REPO / "target/release/stream_driver", REPO / "target/debug/stream_driver"]:
        if c.exists() and os.access(c, os.X_OK):
            return c
    raise FileNotFoundError("stream_driver tidak ditemukan. Build: cargo build --manifest-path crates/ms-sgm-host/Cargo.toml --release --bin stream_driver")


def run(cmd: list[str], env=None) -> subprocess.CompletedProcess:
    p = subprocess.run(cmd, text=True, capture_output=True, env=env)
    if p.returncode != 0:
        raise RuntimeError(f"command failed ({p.returncode}): {' '.join(cmd)}\nstdout:\n{p.stdout}\nstderr:\n{p.stderr}")
    return p


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=50051)
    ap.add_argument("--out-dir", default="/tmp/opencode/protobuf_payment_grpc")
    ap.add_argument("--mode", default="circuit-input", choices=["circuit-input", "semantic"])
    args = ap.parse_args()

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    schema_path = HERE / "payment.schema.json"
    mapping_path = HERE / ("payment.circuit.mapping.json" if args.mode == "circuit-input" else "payment.semantic.mapping.json")
    encoder = find_encoder()
    driver = find_driver()

    def handler(path: str, body: bytes) -> bytes:
        if path != "/msgm.demo.PaymentAuthorization/Authorize":
            raise RuntimeError(f"unknown method: {path}")

        req = decode_payment_request(grpc_unframe(body))
        print(f"[server] decoded PaymentRequest tx_id={req.get('tx_id')} amount={req.get('amount_idr')} {req.get('currency')}")

        # 1) materialize JSON for adapter
        msg_path = out_dir / "payment_request.grpc.json"
        msg_path.write_text(json.dumps(req, indent=2, ensure_ascii=False) + "\n")

        # 2) encode via MS-SGM protobuf adapter
        msgm_path = out_dir / "payment.msgm"
        p = run([str(encoder), "protobuf",
                 "--input", str(msg_path),
                 "--schema", str(schema_path),
                 "--mapping", str(mapping_path),
                 "--mode", args.mode,
                 "--output", str(msgm_path)])
        # manifest
        manifest_path = msgm_path.with_suffix(".manifest.json")
        manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
        enc = manifest.get("encoding", {})

        # 3) process stream
        env = os.environ.copy()
        env.setdefault("MS_SGM_PARTY", "1")
        env.setdefault("RUST_LOG", "warn")
        p2 = run([str(driver), "--input", str(msgm_path)], env=env)
        # take last meaningful line
        engine_note = (p2.stdout + "\n" + p2.stderr).strip().splitlines()[-1] if (p2.stdout + p2.stderr).strip() else "ok"

        receipt = {
            "tx_id": int(req.get("tx_id", 0)),
            "status": "OK",
            "mode": args.mode,
            "schema_hash_hex": manifest.get("schema_hash_hex", ""),
            "input_commitment_hex": manifest.get("input_commitment_hex", ""),
            "instr_count": int(enc.get("instr_count", 0)),
            "block_count": int(enc.get("blocks", 0)),
            "engine_note": engine_note[:200],
        }
        print(f"[server] OK tx_id={receipt['tx_id']} blocks={receipt['block_count']} instr={receipt['instr_count']}")
        return grpc_frame(encode_payment_receipt(receipt))

    print(f"[server] MS-SGM gRPC PaymentAuthorization server")
    print(f"[server] schema={schema_path}")
    print(f"[server] mapping={mapping_path}")
    serve_unary(args.host, args.port, handler)


if __name__ == "__main__":
    main()
