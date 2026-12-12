# MS-SGM Layer 1 — Streaming Bytecode Format (v0.1 draft)

This document defines the **micro-bytecode** format consumed by the host/engine.
It matches the blueprint: 64 KB fixed blocks, O(1) memory, hybrid domain switching,
and compiler-guided batching.

## Block

- Fixed size: **65536 bytes** (64 KiB), one block = one streaming unit.
- The host reads blocks sequentially from a file/pipe/stream and reuses the same
  `StreamingWireBuffer` (no heap growth).

## Block header (little-endian)

| Offset | Size | Field | Description |
|---:|---:|---|---|
| 0  | 4 | `magic` | `0x4D53474D` (`"MSGM"`) |
| 4  | 2 | `version` | Format version (`0x0001`) |
| 6  | 2 | `flags` | Bit0=`HAS_MAC`, Bit1=`LAST_BLOCK` |
| 8  | 4 | `block_id` | Monotonic block sequence number |
| 12 | 4 | `payload_len` | Bytes used in payload (<= 65472) |
| 16 | 2 | `instr_count` | Number of instruction records |
| 18 | 2 | `batch_count` | Number of batches |
| 20 | 4 | `crc32` | CRC32 of payload (0 = not set) |
| 24 | 40 | `reserved` | Zeroed; future use (TEE/nonce binding) |
| 64 | 65472 | `payload` | Instruction records + batch table |

Header is 64 bytes (one cache line).

## Instruction record (8 bytes, aligned)

| Offset | Size | Field | Description |
|---:|---:|---|---|
| 0 | 1 | `opcode` | See opcodes |
| 1 | 1 | `domain` | `0=GC` (garbled circuit), `1=SS` (secret sharing/SPDZ) |
| 2 | 2 | `batch_id` | Batch this instruction belongs to |
| 4 | 2 | `dst_wire` | Destination wire/slot index (recyclable) |
| 6 | 2 | `arg0` | Operand / wire index / immediate selector |

For ops needing more operands, `arg0` points to an extended record in the payload
(extension records are 8-byte aligned and referenced by index).

## Opcodes (initial)

| Code | Name | Domain | Meaning |
|---:|---|---|---|
| 0x01 | `LOAD`    | GC/SS | Load input/share into wire slot |
| 0x02 | `STORE`   | GC/SS | Store output/share from wire slot |
| 0x03 | `XOR`     | GC    | Free-XOR gate (no table) |
| 0x04 | `AND`     | GC    | Authenticated AND (Half-Gates/Three-Halves) |
| 0x10 | `ADD`     | SS    | SPDZ additive share op |
| 0x11 | `MUL`     | SS    | SPDZ multiply (uses MAC) |
| 0x20 | `CMPEQ`   | GC    | Comparison (logic) -> GC |
| 0x30 | `BATCH_BEGIN` | any | Marks batch boundary (RTT grouping) |
| 0x31 | `BATCH_END`   | any | Marks batch boundary |
| 0xFE | `REVEAL_MAC`  | any | Batch MAC check/reveal barrier |
| 0xFF | `NOP`     | any | Padding |

## Hybrid domain switching rule (compiler)

- Arithmetic / mass data transfer -> `domain=SS`.
- Logic comparison / branching -> `domain=GC`.
- Domain transitions must insert a conversion marker (reserved opcode range `0x40..0x4F`).

## Batching

- Independent instructions share a `batch_id` and are placed between
  `BATCH_BEGIN`/`BATCH_END`.
- The transport layer flushes per batch to minimize RTT (see `transport.rs`).

## Wire recycling

- `dst_wire` indices refer to slots in the fixed 64KB wire buffer.
- Compiler emits liveness-safe indices; when a slot's live range ends it may be
  reused. Host enforces zeroization on recycle/fail-stop (Layer 2).

## Circuit I/O mapping (runtime contract, v1)

The C++ bridge (`cpp/src/ms_sgm_bridge.cpp`) and the Rust host (`io_map.rs`) share
this mapping:

- A 64KB MSGM block is the only O(1) buffer.
- **Inputs (bytecode -> circuit):** the bridge scans payload instructions in order
  and collects `LOAD` (`0x01`) `arg0` words. Each word contributes 16 little-endian
  bits to the local party's circuit input vector (`n1` bits for ALICE, `n2` for BOB).
  This makes encoder output (LOAD words) directly consumable by the runtime.
- **Outputs (circuit -> buffer):** on successful authenticated evaluation, the bridge
  writes `n3` output bits little-endian at fixed `OUTPUT_BYTE_OFFSET = HEADER_SIZE + 128`
  inside the same 64KB buffer.
- **Fail-stop:** if the buffer has MSGM magic but invalid header/payload bounds, or if
  authenticated evaluation/MAC verification fails, the bridge returns error and the
  Rust engine wipes the buffer before surfacing the error. No output is released.

Reference demo circuit: `circuits/mem_guard_block.txt` (Bristol, `32 32 33`).
The `ms-sgm-encode mem-guard --value <u32>` command emits a block + manifest
consistent with this mapping.
