#!/usr/bin/env python3
"""
Aplikasi demo: Secure Payment Authorization via gRPC + Protobuf + MS-SGM.

Implementasi ini menggunakan gRPC (HTTP/2 + protobuf biner) sebagai transport:
  client (protobuf/gRPC) -> server (gRPC) -> MS-SGM encoder (protobuf adapter)
  -> .msgm -> stream_driver (O(1) buffer 64KB) -> PaymentReceipt (protobuf/gRPC)

Menjalankan server gRPC lokal secara in-process (thread) lalu mengirim request.
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys, threading
import time
from pathlib import Path

from grpc_lite import grpc_unary_call, serve_unary
from proto_codec import decode_payment_receipt, decode_payment_request, encode_payment_receipt, encode_payment_request, grpc_frame, grpc_unframe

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
    raise FileNotFoundError("stream_driver tidak ditemukan")


def run(cmd: list[str], env=None) -> subprocess.CompletedProcess:
    p = subprocess.run(cmd, text=True, capture_output=True, env=env)
    if p.returncode != 0:
        raise RuntimeError(f"command failed ({p.returncode}): {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return p


def make_handler(out_dir: Path, schema_path: Path, mapping_path: Path, mode: str, encoder: Path, driver: Path):
    def handler(path: str, body: bytes) -> bytes:
        if path != "/msgm.demo.PaymentAuthorization/Authorize":
            raise RuntimeError(f"unknown method: {path}")
        req = decode_payment_request(grpc_unframe(body))
        msg_path = out_dir / "payment_request.grpc.json"
        msg_path.write_text(json.dumps(req, indent=2, ensure_ascii=False) + "\n")
        msgm_path = out_dir / "payment.msgm"
        run([str(encoder), "protobuf", "--input", str(msg_path), "--schema", str(schema_path),
             "--mapping", str(mapping_path), "--mode", mode, "--output", str(msgm_path)])
        manifest_path = msgm_path.with_suffix(".manifest.json")
        manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {}
        enc = manifest.get("encoding", {})
        env = os.environ.copy(); env.setdefault("MS_SGM_PARTY", "1"); env.setdefault("RUST_LOG", "warn")
        p2 = run([str(driver), "--input", str(msgm_path)], env=env)
        engine_note = (p2.stdout + "\n" + p2.stderr).strip().splitlines()[-1] if (p2.stdout + p2.stderr).strip() else "ok"
        receipt = {
            "tx_id": int(req.get("tx_id", 0)),
            "status": "OK",
            "mode": mode,
            "schema_hash_hex": manifest.get("schema_hash_hex", ""),
            "input_commitment_hex": manifest.get("input_commitment_hex", ""),
            "instr_count": int(enc.get("instr_count", 0)),
            "block_count": int(enc.get("blocks", 0)),
            "engine_note": engine_note[:200],
        }
        return grpc_frame(encode_payment_receipt(receipt))
    return handler


def main():
    ap = argparse.ArgumentParser(description="MS-SGM + Protobuf + gRPC demo app")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=50051)
    ap.add_argument("--message", default=str(HERE / "payment_request.json"))
    ap.add_argument("--schema", default=str(HERE / "payment.schema.json"))
    ap.add_argument("--mapping", default=str(HERE / "payment.circuit.mapping.json"))
    ap.add_argument("--mode", choices=["circuit-input", "semantic"], default=None)
    ap.add_argument("--out-dir", default="/tmp/opencode/protobuf_payment_grpc")
    ap.add_argument("--tx-id", type=int)
    ap.add_argument("--amount", type=int)
    ap.add_argument("--otp", type=int)
    ap.add_argument("--high-risk", choices=["true", "false"])
    args = ap.parse_args()

    out_dir = Path(args.out_dir); out_dir.mkdir(parents=True, exist_ok=True)
    schema_path = Path(args.schema)
    mapping_path = Path(args.mapping)
    mapping = json.loads(mapping_path.read_text())
    mode = args.mode or mapping.get("mode", "circuit-input")
    encoder = find_encoder()
    driver = find_driver()

    msg = json.loads(Path(args.message).read_text())
    if args.tx_id is not None: msg["tx_id"] = args.tx_id
    if args.amount is not None: msg["amount_idr"] = args.amount
    if args.otp is not None: msg["otp_code"] = args.otp
    if args.high_risk is not None: msg["is_high_risk"] = args.high_risk == "true"

    print("=== Secure Payment Authorization (gRPC + Protobuf + MS-SGM) ===")
    print(f"proto   : {HERE/'payment.proto'}")
    print(f"service : msgm.demo.PaymentAuthorization/Authorize")
    print(f"mode    : {mode}")
    print(f"tx_id   : {msg.get('tx_id')}")
    print(f"amount  : {msg.get('amount_idr')} {msg.get('currency')}")
    print()

    # Start gRPC server in background thread
    handler = make_handler(out_dir, schema_path, mapping_path, mode, encoder, driver)
    server_err = []
    def run_server():
        try:
            serve_unary(args.host, args.port, handler)
        except Exception as e:
            server_err.append(e)

    t = threading.Thread(target=run_server, daemon=True)
    t.start()
    time.sleep(0.2)

    # Client call (gRPC over HTTP/2, protobuf binary)
    payload = grpc_frame(encode_payment_request(msg))
    print(f"[client] gRPC unary call -> http://{args.host}:{args.port}/msgm.demo.PaymentAuthorization/Authorize")
    print(f"[client] request payload: {len(payload)} bytes (protobuf binary, grpc-framed)")
    resp = grpc_unary_call(args.host, args.port, "/msgm.demo.PaymentAuthorization/Authorize", payload)
    receipt = decode_payment_receipt(grpc_unframe(resp))

    print()
    print("=== PaymentReceipt (diterima via gRPC/protobuf) ===")
    print(f"status             : {receipt.get('status')}")
    print(f"tx_id              : {receipt.get('tx_id')}")
    print(f"mode               : {receipt.get('mode')}")
    print(f"schema_hash        : {receipt.get('schema_hash_hex')}")
    print(f"input_commitment   : {receipt.get('input_commitment_hex')}")
    print(f"instr_count        : {receipt.get('instr_count')}")
    print(f"block_count        : {receipt.get('block_count')}")
    print(f"engine_note        : {receipt.get('engine_note')}")
    print()
    print("=== RESULT ===")
    print(f"Status : {receipt.get('status')} (gRPC round-trip + MS-SGM pipeline selesai)")
    print(f"Artefak: {out_dir}")

    # stop process (server thread is daemon)
    sys.stdout.flush()
    sys.stderr.flush()
    os._exit(0)


if __name__ == "__main__":
    main()
