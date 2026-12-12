#!/usr/bin/env python3
"""gRPC client (demo) untuk PaymentAuthorization.

Mengirim PaymentRequest sebagai protobuf biner via gRPC/HTTP2 ke server,
lalu menampilkan PaymentReceipt.

Contoh:
  python3 examples/protobuf_payment/client.py --port 50051
  python3 examples/protobuf_payment/client.py --amount 9900000 --otp 123456
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path

from grpc_lite import grpc_unary_call
from proto_codec import decode_payment_receipt, encode_payment_request, grpc_frame, grpc_unframe

HERE = Path(__file__).resolve().parent


def main():
    ap = argparse.ArgumentParser(description="gRPC client - PaymentAuthorization")
    ap.add_argument("--host", default="127.0.0.1")
    ap.add_argument("--port", type=int, default=50051)
    ap.add_argument("--message", default=str(HERE / "payment_request.json"))
    ap.add_argument("--tx-id", type=int)
    ap.add_argument("--amount", type=int)
    ap.add_argument("--otp", type=int)
    ap.add_argument("--high-risk", choices=["true", "false"])
    args = ap.parse_args()

    msg = json.loads(Path(args.message).read_text())
    if args.tx_id is not None:
        msg["tx_id"] = args.tx_id
    if args.amount is not None:
        msg["amount_idr"] = args.amount
    if args.otp is not None:
        msg["otp_code"] = args.otp
    if args.high_risk is not None:
        msg["is_high_risk"] = args.high_risk == "true"

    print("=== gRPC Client: PaymentAuthorization.Authorize ===")
    print(f"target : {args.host}:{args.port}")
    print(f"method : /msgm.demo.PaymentAuthorization/Authorize")
    print(f"tx_id  : {msg.get('tx_id')}")
    print(f"amount : {msg.get('amount_idr')} {msg.get('currency')}")
    print(f"channel: {msg.get('channel')}")

    payload = grpc_frame(encode_payment_request(msg))
    print(f"request: {len(payload)} bytes (gRPC-framed protobuf)")

    resp = grpc_unary_call(args.host, args.port, "/msgm.demo.PaymentAuthorization/Authorize", payload)
    receipt = decode_payment_receipt(grpc_unframe(resp))

    print()
    print("=== PaymentReceipt (protobuf via gRPC) ===")
    print(f"status             : {receipt.get('status')}")
    print(f"tx_id              : {receipt.get('tx_id')}")
    print(f"mode               : {receipt.get('mode')}")
    print(f"schema_hash        : {receipt.get('schema_hash_hex')}")
    print(f"input_commitment   : {receipt.get('input_commitment_hex')}")
    print(f"instr_count        : {receipt.get('instr_count')}")
    print(f"block_count        : {receipt.get('block_count')}")
    print(f"engine_note        : {receipt.get('engine_note')}")


if __name__ == "__main__":
    main()
