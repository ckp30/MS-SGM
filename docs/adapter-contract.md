# Adapter Contract (v1) — Decision

## Status (2026-12-12)

This document locks the adapter contract for MS-SGM v1 bytecode (`MSGM` v1).

## Modes

### `circuit-input` — **STABLE (runtime contract)**
- Purpose: map domain input into circuit input bits.
- Contract: emit `LOAD` instructions whose `arg0` words are consumed in payload order and mapped
  little-endian to the local party circuit input bits (`load_arg0_words_le_to_party_input_bits`).
- This is the only mode guaranteed compatible with the current runtime/bridge path (see mem_guard).
- Adapters MUST validate total packed bits against the declared `InputLayout` (`n1`/target budget).

### `semantic` — **EXPERIMENTAL (lowering-level only, non-executable contract)**
- Purpose: express domain-aware lowering intent (SS for data movement/arithmetic, GC for
  compare/authorization) and produce deterministic IR + manifest/commitments.
- Limitation (IR v1): instruction encoding is 8 bytes (`op,domain,batch_id,dst_wire,arg0`) and does
  not carry explicit lhs/rhs operands or multi-word value identities. Therefore `CmpEq`/multi-word
  semantic lowering is **not a self-contained executable semantic contract** in v1 bytecode.
- Adapters MUST mark semantic outputs as experimental in manifest notes.
- Do NOT claim malicious-secure semantic execution from semantic-mode bytecode alone.

## Determinism & provenance (required for all adapters)
- Canonical field order declared by schema/mapping (CSV: schema order; Protobuf: tag ascending; SQL: schema order).
- Manifest MUST include: adapter name/version, mode, source, schema_hash_hex, input_commitment_hex,
  record_count, field_order, domain/input policy, canonical notes, encoding info.
- Numeric normalization: plain decimal integers only (no exponent, no leading `+`).
- Streaming policy: current implementations are `buffered_with_limits` (input read + rows buffered;
  limits enforced). True streaming requires incremental block emission API.

## v2 track (required to promote `semantic` to executable)
To make `semantic` executable/contract-stable, introduce a versioned IR/bytecode extension:
1. Extend instruction encoding (or add typed extension records) to carry explicit operands
   (lhs/rhs wire refs), immediates with width, and multi-word value handles.
2. Define canonical encoding for multi-word compare/arithmetic.
3. Update validator, planner/packer, host executor, and C++ bridge/runtime semantics together.
4. Add cross-layer golden vectors (encoder bytes -> runtime result/fail-stop behavior).
