#!/usr/bin/env python3
"""Generate a sample MS-SGM streaming bytecode (.msgm) file.

Format matches docs/bytecode-format.md (64KB fixed blocks).
"""
import argparse
import struct
import sys

MAGIC = 0x4D53474D  # "MSGM"
VERSION = 0x0001
BLOCK_SIZE = 65536
HEADER_SIZE = 64
INSTR_SIZE = 8
FLAG_HAS_MAC = 0x0001
FLAG_LAST_BLOCK = 0x0002

# Opcodes (subset)
OP_LOAD = 0x01
OP_XOR = 0x03
OP_AND = 0x04
OP_CMP_EQ = 0x20
OP_BATCH_BEGIN = 0x30
OP_BATCH_END = 0x31
OP_REVEAL_MAC = 0xFE
OP_NOP = 0xFF

DOMAIN_GC = 0
DOMAIN_SS = 1


def enc_instr(opcode, domain, batch_id, dst_wire, arg0):
    return struct.pack('<BBHHH', opcode & 0xFF, domain & 0xFF, batch_id & 0xFFFF, dst_wire & 0xFFFF, arg0 & 0xFFFF)


def make_block(block_id, instructions, last=False, batch_count=1):
    payload = b''.join(instructions)
    if len(payload) > BLOCK_SIZE - HEADER_SIZE:
        raise ValueError('too many instructions for one 64KB block')
    flags = FLAG_HAS_MAC | (FLAG_LAST_BLOCK if last else 0)
    header = struct.pack(
        '<IHHIIHHI',
        MAGIC,
        VERSION,
        flags,
        block_id,
        len(payload),
        len(instructions),
        batch_count,
        0,  # crc32 (unset)
    )
    # pad header to 64 bytes
    header = header + b'\x00' * (HEADER_SIZE - len(header))
    block = header + payload
    block = block + b'\x00' * (BLOCK_SIZE - len(block))
    return block


def sample_instructions(block_id, n=32):
    """Create a small mixed GC/SS batch as a realistic-looking example."""
    ins = []
    batch_id = block_id & 0xFFFF
    ins.append(enc_instr(OP_BATCH_BEGIN, DOMAIN_GC, batch_id, 0, 0))
    for i in range(n):
        # Mix: LOAD, XOR/AND (GC), CMP (GC), with some SS ADD/MUL markers
        dst = i % 1024
        if i % 5 == 0:
            ins.append(enc_instr(OP_LOAD, DOMAIN_GC, batch_id, dst, i & 0xFFFF))
        elif i % 5 == 1:
            ins.append(enc_instr(OP_XOR, DOMAIN_GC, batch_id, dst, (i - 1) & 0xFFFF))
        elif i % 5 == 2:
            ins.append(enc_instr(OP_AND, DOMAIN_GC, batch_id, dst, (i - 1) & 0xFFFF))
        elif i % 5 == 3:
            ins.append(enc_instr(OP_CMP_EQ, DOMAIN_GC, batch_id, dst, (i - 2) & 0xFFFF))
        else:
            # SS-domain op (example of hybrid switching marker in payload stream)
            ins.append(enc_instr(OP_LOAD, DOMAIN_SS, batch_id, dst, i & 0xFFFF))
    ins.append(enc_instr(OP_REVEAL_MAC, DOMAIN_GC, batch_id, 0, 0))
    ins.append(enc_instr(OP_BATCH_END, DOMAIN_GC, batch_id, 0, 0))
    return ins


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--blocks', type=int, default=8, help='number of 64KB blocks')
    ap.add_argument('--instr-per-block', type=int, default=32)
    ap.add_argument('-o', '--output', default='sample.msgm')
    args = ap.parse_args()

    with open(args.output, 'wb') as f:
        for i in range(args.blocks):
            last = (i == args.blocks - 1)
            ins = sample_instructions(i, args.instr_per_block)
            f.write(make_block(i, ins, last=last, batch_count=1))
    total = args.blocks * BLOCK_SIZE
    print(f'wrote {args.output}: {args.blocks} blocks, {total} bytes ({total/1024:.1f} KiB)')


if __name__ == '__main__':
    main()
