#!/usr/bin/env python3
"""Encode a bank transaction JSON into MS-SGM 64KB streaming bytecode blocks (.msgm).

This is a demo encoder for the examples/ directory. It:
- reads a transaction JSON
- canonicalizes it (stable JSON bytes)
- packs bytes into 64KB blocks (MSGM header + instruction records)
- emits a simple instruction stream: BATCH_BEGIN, LOAD* (payload bytes), CMP_EQ
  (integrity tag placeholder), REVEAL_MAC, BATCH_END

Real Layer 1 would compile to authenticated garbled-circuit/secret-sharing
bytecode; this encoder produces a structurally valid block stream for the host.
"""
import argparse
import hashlib
import json
import struct
from pathlib import Path

MAGIC = 0x4D53474D  # "MSGM"
VERSION = 0x0001
BLOCK_SIZE = 65536
HEADER_SIZE = 64
INSTR_SIZE = 8
FLAG_HAS_MAC = 0x0001
FLAG_LAST_BLOCK = 0x0002

# Opcodes/domains (match docs/bytecode-format.md)
OP_LOAD = 0x01
OP_STORE = 0x02
OP_CMP_EQ = 0x20
OP_BATCH_BEGIN = 0x30
OP_BATCH_END = 0x31
OP_REVEAL_MAC = 0xFE
OP_NOP = 0xFF
DOMAIN_GC = 0
DOMAIN_SS = 1


def enc_instr(opcode, domain, batch_id, dst_wire, arg0):
    return struct.pack('<BBHHH', opcode & 0xFF, domain & 0xFF,
                       batch_id & 0xFFFF, dst_wire & 0xFFFF, arg0 & 0xFFFF)


def make_block(block_id, instructions, last=False, batch_count=1):
    payload = b''.join(instructions)
    if len(payload) > BLOCK_SIZE - HEADER_SIZE:
        raise ValueError(f'payload too large for one 64KB block: {len(payload)} bytes')
    flags = FLAG_HAS_MAC | (FLAG_LAST_BLOCK if last else 0)
    header = struct.pack(
        '<IHHIIHHI',
        MAGIC, VERSION, flags, block_id,
        len(payload), len(instructions), batch_count, 0,
    )
    header = header + b'\x00' * (HEADER_SIZE - len(header))
    block = header + payload
    block = block + b'\x00' * (BLOCK_SIZE - len(block))
    return block


def chunk_bytes(data: bytes, n: int):
    for i in range(0, len(data), n):
        yield data[i:i+n]


def build_transaction_instructions(tx_bytes: bytes, block_id: int):
    """Map transaction bytes into a simple GC/SS instruction stream."""
    batch_id = block_id & 0xFFFF
    ins = [enc_instr(OP_BATCH_BEGIN, DOMAIN_GC, batch_id, 0, 0)]

    # LOAD bytes into wire slots (2 bytes per instruction arg/immediate slot).
    # Domain SS for data movement, GC for compare/authorize.
    wire = 0
    for chunk in chunk_bytes(tx_bytes, 2):
        val = int.from_bytes(chunk, 'little')
        domain = DOMAIN_SS if (wire % 3 != 0) else DOMAIN_GC
        ins.append(enc_instr(OP_LOAD, domain, batch_id, wire & 0xFFFF, val))
        wire += 1

    # Integrity/authorization placeholders (real compiler would emit real gates):
    digest = hashlib.sha256(tx_bytes).digest()
    for i in range(0, 8, 2):  # 4 compare instructions from digest
        val = int.from_bytes(digest[i:i+2], 'little')
        ins.append(enc_instr(OP_CMP_EQ, DOMAIN_GC, batch_id, (1000 + i) & 0xFFFF, val))

    ins.append(enc_instr(OP_REVEAL_MAC, DOMAIN_GC, batch_id, 0, 0))
    ins.append(enc_instr(OP_BATCH_END, DOMAIN_GC, batch_id, 0, 0))
    return ins


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--input', required=True, help='transaction JSON file')
    ap.add_argument('--output', required=True, help='output .msgm file')
    ap.add_argument('--max-bytes-per-block', type=int, default=4096,
                    help='max tx bytes embedded per block (demo)')
    args = ap.parse_args()

    tx_obj = json.loads(Path(args.input).read_text())
    # Canonical JSON bytes (stable encoding)
    tx_bytes = json.dumps(tx_obj, separators=(',', ':'), ensure_ascii=False).encode('utf-8')
    tx_hash = hashlib.sha256(tx_bytes).hexdigest()

    chunks = list(chunk_bytes(tx_bytes, args.max_bytes_per_block))
    if not chunks:
        chunks = [b'']

    with open(args.output, 'wb') as f:
        for i, chunk in enumerate(chunks):
            last = (i == len(chunks) - 1)
            ins = build_transaction_instructions(chunk, i)
            f.write(make_block(i, ins, last=last, batch_count=1))

    total = len(chunks) * BLOCK_SIZE
    print(f'input:  {args.input}')
    print(f'output: {args.output}')
    print(f'tx_id:  {tx_obj.get("transaction_id")}')
    print(f'tx_sha256: {tx_hash}')
    print(f'tx_bytes:  {len(tx_bytes)}')
    print(f'blocks: {len(chunks)} x 64KB = {total} bytes')


if __name__ == '__main__':
    main()
