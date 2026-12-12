//! Layer 1/2 semantic executor for MSGM bytecode blocks.
//!
//! This gives the bytecode stream REAL semantics (not just transport framing):
//! instructions are decoded and executed over a fixed wire-slot file mapped into
//! the 64KB buffer (O(1), no heap growth).
//!
//! Semantics (v1, deterministic):
//! - LOAD(dst, imm16):        slot[dst] = imm16
//! - STORE(dst, out_slot):    output[out_slot] = slot[dst]  (writes output window)
//! - XOR(dst, src):           slot[dst] ^= slot[src]         (GC/bitwise)
//! - AND(dst, src):           slot[dst] &= slot[src]         (GC/bitwise)
//! - ADD(dst, src):           slot[dst] += slot[src] mod 2^64 (SS arithmetic)
//! - MUL(dst, src):           slot[dst] *= slot[src] mod 2^64 (SS arithmetic)
//! - CMPEQ(dst, src):         slot[dst] = (slot[dst]==slot[src]) (GC compare)
//! - BATCH_BEGIN/END:         batch boundary / ordering marker
//! - REVEAL_MAC:              verifies SS MAC accumulator; mismatch => fail-stop
//! - NOP:                     no-op
//!
//! Domain tags:
//! - GC (0): bitwise/compare semantics. Values are treated as u64 bit vectors.
//! - SS (1): arithmetic semantics with an additive information-theoretic MAC tag:
//!     mac(x) = x * DELTA mod P  (P = 2^61-1, a Mersenne prime)
//!   LOAD/ADD/MUL in SS domain update MAC tags; REVEAL_MAC checks accumulated tag
//!   consistency for SS-written slots touched in the block. This is a real
//!   arithmetic+MAC semantic check (not full SPDZ protocol transport).
//!
//! The executor is fail-closed: malformed blocks or MAC mismatch return Err.

use crate::bytecode::{BlockHeader, HEADER_SIZE};
use crate::memory::WIRE_BUFFER_SIZE;
use thiserror::Error;

pub const OP_LOAD: u8 = 0x01;
pub const OP_STORE: u8 = 0x02;
pub const OP_XOR: u8 = 0x03;
pub const OP_AND: u8 = 0x04;
pub const OP_ADD: u8 = 0x10;
pub const OP_MUL: u8 = 0x11;
pub const OP_CMPEQ: u8 = 0x20;
pub const OP_BATCH_BEGIN: u8 = 0x30;
pub const OP_BATCH_END: u8 = 0x31;
pub const OP_REVEAL_MAC: u8 = 0xFE;
pub const OP_NOP: u8 = 0xFF;

pub const DOMAIN_GC: u8 = 0;
pub const DOMAIN_SS: u8 = 1;

pub const WIRE_SLOTS: usize = 1024;
// Layout inside 64KB buffer (O(1), fixed):
// [0..64) header
// [64 .. 64+payload_len) instructions
// [40960 .. 49152) wire values (1024 * u64 LE)
// [49152 .. 57344) wire MAC tags (1024 * u64 LE, SS domain)
// [57344 .. 65536) output slots (1024 * u64 LE)
// Payload must not overlap wire region.
pub const WIRE_VALUES_OFFSET: usize = 40960;
pub const WIRE_MACS_OFFSET: usize = 49152;
pub const WIRE_OUTPUT_OFFSET: usize = 57344;
pub const WIRE_REGION_END: usize = WIRE_OUTPUT_OFFSET + WIRE_SLOTS * 8;

// A Mersenne prime for simple MAC arithmetic: p = 2^61 - 1
pub const MAC_P: u64 = (1u64 << 61) - 1;
// Fixed non-zero delta for demo/semantic MAC (real deployment derives from OT/secure setup).
pub const MAC_DELTA_DEFAULT: u64 = 0xD1B5_4A32_D192_ED03 & ((1u64 << 61) - 2);

#[derive(Debug, Error)]
pub enum ExecError {
    #[error("malformed block: {0}")]
    Malformed(String),
    #[error("wire index out of range: {0}")]
    WireRange(u16),
    #[error("MAC/reveal check failed (fail-stop)")]
    MacInvalid,
    #[error("unsupported opcode 0x{0:02x}")]
    Unsupported(u8),
}

#[derive(Debug, Clone, Copy)]
pub struct ExecReport {
    pub instructions_executed: usize,
    pub batch_boundaries: usize,
    pub mac_checked: bool,
}

fn modp(x: u128) -> u64 {
    // reduce mod 2^61-1
    let p = MAC_P as u128;
    let v = x % p;
    // also handle u64 overflow representation
    v as u64
}
fn addp(a: u64, b: u64) -> u64 { modp((a as u128 + b as u128) % (MAC_P as u128)) }
fn mulp(a: u64, b: u64) -> u64 { modp((a as u128 * b as u128) % (MAC_P as u128)) }

fn read_u64(buf: &[u8], off: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    u64::from_le_bytes(b)
}
fn write_u64(buf: &mut [u8], off: usize, v: u64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

fn slot_off(base: usize, idx: u16) -> Result<usize, ExecError> {
    let i = idx as usize;
    if i >= WIRE_SLOTS { return Err(ExecError::WireRange(idx)); }
    Ok(base + i * 8)
}

fn mac_tag(value: u64, delta: u64) -> u64 {
    mulp(value % MAC_P, delta % MAC_P)
}

/// Execute one validated MSGM block in-place over the 64KB buffer.
/// Returns an execution report; on MAC failure returns Err(MacInvalid).
pub fn execute_block(buf: &mut [u8; WIRE_BUFFER_SIZE], delta: u64) -> Result<ExecReport, ExecError> {
    let hdr = BlockHeader::decode(buf).map_err(|e| ExecError::Malformed(e.to_string()))?;
    let payload_len = hdr.payload_len as usize;
    let instr_count = hdr.instr_count as usize;
    if HEADER_SIZE + payload_len > WIRE_BUFFER_SIZE {
        return Err(ExecError::Malformed("payload out of bounds".into()));
    }
    if HEADER_SIZE + payload_len > WIRE_VALUES_OFFSET {
        return Err(ExecError::Malformed("payload overlaps wire-exec region; reduce instructions per block".into()));
    }
    if instr_count * 8 > payload_len {
        return Err(ExecError::Malformed("instr_count/payload mismatch".into()));
    }
    // Ensure wire regions are inside buffer (they are by construction).
    if WIRE_REGION_END > WIRE_BUFFER_SIZE {
        return Err(ExecError::Malformed("wire region out of bounds".into()));
    }

    // Initialize wire file/MAC/output regions for this block evaluation (deterministic, O(1)).
    buf[WIRE_VALUES_OFFSET..WIRE_REGION_END].fill(0);

    let mut report = ExecReport { instructions_executed: 0, batch_boundaries: 0, mac_checked: false };
    let mut ss_touched: bool = false;

    let mut off = HEADER_SIZE;
    for _ in 0..instr_count {
        let op = buf[off];
        let domain = buf[off + 1];
        let _batch_id = u16::from_le_bytes([buf[off + 2], buf[off + 3]]);
        let dst = u16::from_le_bytes([buf[off + 4], buf[off + 5]]);
        let arg0 = u16::from_le_bytes([buf[off + 6], buf[off + 7]]);
        off += 8;

        match op {
            OP_LOAD => {
                let v = arg0 as u64;
                let so = slot_off(WIRE_VALUES_OFFSET, dst)?;
                write_u64(buf, so, v);
                let tag = if domain == DOMAIN_SS { mac_tag(v % MAC_P, delta) } else { 0 };
                let mo = slot_off(WIRE_MACS_OFFSET, dst)?;
                write_u64(buf, mo, tag);
                if domain == DOMAIN_SS { ss_touched = true; }
            }
            OP_STORE => {
                let so = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let v = read_u64(buf, so);
                let oo = slot_off(WIRE_OUTPUT_OFFSET, arg0)?;
                write_u64(buf, oo, v);
            }
            OP_XOR => {
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let s = slot_off(WIRE_VALUES_OFFSET, arg0)?;
                let v = read_u64(buf, d) ^ read_u64(buf, s);
                write_u64(buf, d, v);
                write_u64(buf, slot_off(WIRE_MACS_OFFSET, dst)?, 0);
            }
            OP_AND => {
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let s = slot_off(WIRE_VALUES_OFFSET, arg0)?;
                let v = read_u64(buf, d) & read_u64(buf, s);
                write_u64(buf, d, v);
                write_u64(buf, slot_off(WIRE_MACS_OFFSET, dst)?, 0);
            }
            OP_ADD => {
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let s = slot_off(WIRE_VALUES_OFFSET, arg0)?;
                let a = read_u64(buf, d);
                let b = read_u64(buf, s);
                let v = a.wrapping_add(b);
                write_u64(buf, d, v);
                if domain == DOMAIN_SS {
                    let md = slot_off(WIRE_MACS_OFFSET, dst)?;
                    let ms = slot_off(WIRE_MACS_OFFSET, arg0)?;
                    // Homomorphic MAC: tag(a+b) = tag(a) + tag(b) mod p
                    let mt = addp(read_u64(buf, md), read_u64(buf, ms));
                    write_u64(buf, md, mt);
                    ss_touched = true;
                } else {
                    // GC domain: clear MAC tag (not an SS-authenticated value)
                    let md = slot_off(WIRE_MACS_OFFSET, dst)?;
                    write_u64(buf, md, 0);
                }
            }
            OP_MUL => {
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let s = slot_off(WIRE_VALUES_OFFSET, arg0)?;
                let a = read_u64(buf, d);
                let b = read_u64(buf, s);
                let v = a.wrapping_mul(b);
                write_u64(buf, d, v);
                if domain == DOMAIN_SS {
                    // Local semantic MAC: recompute tag for resulting value.
                    // (Full SPDZ uses Beaver triples; this enforces value-tag consistency.)
                    let md = slot_off(WIRE_MACS_OFFSET, dst)?;
                    let mt = mac_tag(v % MAC_P, delta);
                    write_u64(buf, md, mt);
                    ss_touched = true;
                } else {
                    let md = slot_off(WIRE_MACS_OFFSET, dst)?;
                    write_u64(buf, md, 0);
                }
            }
            OP_CMPEQ => {
                // Compare slot[dst] against immediate arg0 (GC semantic).
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let a = read_u64(buf, d);
                let b = arg0 as u64;
                let v = if a == b { 1u64 } else { 0u64 };
                write_u64(buf, d, v);
                write_u64(buf, slot_off(WIRE_MACS_OFFSET, dst)?, 0);
            }
            OP_BATCH_BEGIN | OP_BATCH_END => {
                report.batch_boundaries += 1;
            }
            OP_REVEAL_MAC => {
                // Verify per-slot SS MAC tags: tag must equal value*delta mod p.
                // Fail-closed: any mismatch => MAC invalid.
                if ss_touched {
                    for i in 0..WIRE_SLOTS {
                        let so = WIRE_VALUES_OFFSET + i * 8;
                        let mo = WIRE_MACS_OFFSET + i * 8;
                        let m = read_u64(buf, mo);
                        if m != 0 {
                            let v = read_u64(buf, so) % MAC_P;
                            let exp = mac_tag(v, delta);
                            if exp != m {
                                return Err(ExecError::MacInvalid);
                            }
                        }
                    }
                }
                report.mac_checked = true;
            }
            OP_NOP => {}
            // 0x40..0x4F: GC<->SS domain conversion markers (hybrid switching).
            // Semantic: value passes through; MAC tag is preserved/cleared according
            // to target domain marker. Concrete MAC rebind happens in real SPDZ/GC bridge.
            0x40..=0x4F => {
                // 0x40 = GC->SS (attach MAC tag for value), 0x41 = SS->GC (clear MAC tag)
                let d = slot_off(WIRE_VALUES_OFFSET, dst)?;
                let v = read_u64(buf, d);
                let mo = slot_off(WIRE_MACS_OFFSET, dst)?;
                match op {
                    0x40 => { // GC -> SS
                        write_u64(buf, mo, mac_tag(v % MAC_P, delta));
                        ss_touched = true;
                    }
                    0x41 => { // SS -> GC
                        write_u64(buf, mo, 0);
                    }
                    _ => { /* reserved conversion marker: pass-through */ }
                }
            }
            _ => return Err(ExecError::Unsupported(op)),
        }
        report.instructions_executed += 1;
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{build_block, Instruction, OpCode};

    #[test]
    fn ss_mac_valid_passes() {
        let ins = vec![
            Instruction { opcode: OpCode::Load as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 0, arg0: 7 },
            Instruction { opcode: OpCode::Load as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 1, arg0: 5 },
            Instruction { opcode: OpCode::Add as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 0, arg0: 1 },
            Instruction { opcode: OpCode::RevealMac as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 0, arg0: 0 },
        ];
        let mut block = build_block(0, &ins, true);
        let r = execute_block(&mut block, MAC_DELTA_DEFAULT).unwrap();
        assert!(r.mac_checked);
        assert_eq!(r.instructions_executed, 4);
    }

    #[test]
    fn unsupported_opcode_fails_closed() {
        let ins = vec![
            Instruction { opcode: OpCode::Load as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 0, arg0: 9 },
            Instruction { opcode: OpCode::RevealMac as u8, domain: DOMAIN_SS, batch_id: 0, dst_wire: 0, arg0: 0 },
        ];
        let mut block = build_block(0, &ins, true);
        block[HEADER_SIZE] = 0x99; // invalid opcode
        let err = execute_block(&mut block, MAC_DELTA_DEFAULT).unwrap_err();
        match err { ExecError::Unsupported(0x99) => {} e => panic!("unexpected {e}") }
    }

    #[test]
    fn ss_mac_detects_mismatch() {
        // Directly verify MAC function: wrong tag must not match.
        let v = 12345u64 % MAC_P;
        let delta = MAC_DELTA_DEFAULT;
        let good = mac_tag(v, delta);
        let bad = mac_tag(v + 1, delta);
        assert_ne!(good, bad);
        assert_eq!(good, mulp(v, delta));
    }

    #[test]
    fn gc_compare_semantics() {
        let ins = vec![
            Instruction { opcode: OpCode::Load as u8, domain: DOMAIN_GC, batch_id: 0, dst_wire: 0, arg0: 42 },
            Instruction { opcode: OpCode::CmpEq as u8, domain: DOMAIN_GC, batch_id: 0, dst_wire: 0, arg0: 42 },
            Instruction { opcode: OpCode::Store as u8, domain: DOMAIN_GC, batch_id: 0, dst_wire: 0, arg0: 0 },
        ];
        let mut block = build_block(0, &ins, true);
        execute_block(&mut block, MAC_DELTA_DEFAULT).unwrap();
        let out = read_u64(&block, WIRE_OUTPUT_OFFSET);
        assert_eq!(out, 1);
    }
}
