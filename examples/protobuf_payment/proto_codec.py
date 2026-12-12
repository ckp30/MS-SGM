"""Minimal protobuf wire codec for PaymentRequest/PaymentReceipt (no deps).

This implements real protobuf binary wire encoding (varint + length-delimited)
for the specific messages defined in payment.proto. It is intentionally small
and dependency-free so the demo runs in constrained environments.
"""
from __future__ import annotations

from typing import Dict, Tuple


def _enc_varint(v: int) -> bytes:
    if v < 0:
        v = (1 << 64) + v
    out = bytearray()
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            break
    return bytes(out)


def _dec_varint(buf: bytes, pos: int) -> Tuple[int, int]:
    shift = 0
    result = 0
    while True:
        if pos >= len(buf):
            raise ValueError("unexpected EOF while decoding varint")
        b = buf[pos]
        pos += 1
        result |= (b & 0x7F) << shift
        if not (b & 0x80):
            return result, pos
        shift += 7
        if shift > 70:
            raise ValueError("varint too long")


def _key(field_no: int, wire_type: int) -> bytes:
    return _enc_varint((field_no << 3) | wire_type)


def _enc_u64(field_no: int, value: int) -> bytes:
    return _key(field_no, 0) + _enc_varint(int(value))


def _enc_bool(field_no: int, value: bool) -> bytes:
    return _key(field_no, 0) + _enc_varint(1 if value else 0)


def _enc_str(field_no: int, value: str) -> bytes:
    b = value.encode("utf-8")
    return _key(field_no, 2) + _enc_varint(len(b)) + b


def encode_payment_request(msg: Dict) -> bytes:
    # Field numbers follow payment.proto
    out = bytearray()
    out += _enc_u64(1, int(msg["tx_id"]))
    out += _enc_str(2, str(msg["sender_account"]))
    out += _enc_str(3, str(msg["receiver_account"]))
    out += _enc_u64(4, int(msg["amount_idr"]))
    out += _enc_u64(5, int(msg["fee_idr"]))  # uint32 encoded as varint
    out += _enc_str(6, str(msg["currency"]))
    out += _enc_str(7, str(msg["channel"]))
    out += _enc_str(8, str(msg["device_id"]))
    out += _enc_u64(9, int(msg["otp_code"]))
    out += _enc_bool(10, bool(msg["is_high_risk"]))
    return bytes(out)


def decode_payment_request(buf: bytes) -> Dict:
    msg: Dict = {}
    pos = 0
    while pos < len(buf):
        tag, pos = _dec_varint(buf, pos)
        field_no = tag >> 3
        wt = tag & 0x7
        if wt == 0:
            val, pos = _dec_varint(buf, pos)
            if field_no == 1:
                msg["tx_id"] = val
            elif field_no == 4:
                msg["amount_idr"] = val
            elif field_no == 5:
                msg["fee_idr"] = val
            elif field_no == 9:
                msg["otp_code"] = val
            elif field_no == 10:
                msg["is_high_risk"] = bool(val)
            else:
                pass  # unknown
        elif wt == 2:
            ln, pos = _dec_varint(buf, pos)
            raw = buf[pos:pos + ln]
            pos += ln
            val = raw.decode("utf-8")
            if field_no == 2:
                msg["sender_account"] = val
            elif field_no == 3:
                msg["receiver_account"] = val
            elif field_no == 6:
                msg["currency"] = val
            elif field_no == 7:
                msg["channel"] = val
            elif field_no == 8:
                msg["device_id"] = val
        elif wt == 5:
            pos += 4
        elif wt == 1:
            pos += 8
        else:
            raise ValueError(f"unsupported wire type {wt} for field {field_no}")
    return msg


def encode_payment_receipt(msg: Dict) -> bytes:
    out = bytearray()
    out += _enc_u64(1, int(msg.get("tx_id", 0)))
    out += _enc_str(2, str(msg.get("status", "")))
    out += _enc_str(3, str(msg.get("mode", "")))
    out += _enc_str(4, str(msg.get("schema_hash_hex", "")))
    out += _enc_str(5, str(msg.get("input_commitment_hex", "")))
    out += _enc_u64(6, int(msg.get("instr_count", 0)))
    out += _enc_u64(7, int(msg.get("block_count", 0)))
    out += _enc_str(8, str(msg.get("engine_note", "")))
    return bytes(out)


def decode_payment_receipt(buf: bytes) -> Dict:
    msg: Dict = {}
    pos = 0
    while pos < len(buf):
        tag, pos = _dec_varint(buf, pos)
        field_no = tag >> 3
        wt = tag & 0x7
        if wt == 0:
            val, pos = _dec_varint(buf, pos)
            if field_no == 1:
                msg["tx_id"] = val
            elif field_no == 6:
                msg["instr_count"] = val
            elif field_no == 7:
                msg["block_count"] = val
        elif wt == 2:
            ln, pos = _dec_varint(buf, pos)
            val = buf[pos:pos + ln].decode("utf-8")
            pos += ln
            if field_no == 2:
                msg["status"] = val
            elif field_no == 3:
                msg["mode"] = val
            elif field_no == 4:
                msg["schema_hash_hex"] = val
            elif field_no == 5:
                msg["input_commitment_hex"] = val
            elif field_no == 8:
                msg["engine_note"] = val
        elif wt == 5:
            pos += 4
        elif wt == 1:
            pos += 8
        else:
            raise ValueError(f"unsupported wire type {wt}")
    return msg


def grpc_frame(payload: bytes, compressed: int = 0) -> bytes:
    # gRPC message framing: 1 byte compressed + 4 bytes big-endian length + payload
    return bytes([compressed]) + len(payload).to_bytes(4, "big") + payload


def grpc_unframe(buf: bytes) -> bytes:
    if len(buf) < 5:
        raise ValueError("grpc frame too short")
    compressed = buf[0]
    ln = int.from_bytes(buf[1:5], "big")
    if compressed != 0:
        raise ValueError("compressed gRPC payload not supported in demo")
    if len(buf) < 5 + ln:
        raise ValueError("incomplete gRPC frame")
    return buf[5:5 + ln]
