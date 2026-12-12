//! Circuit <-> 64KB buffer I/O mapping contract.
//!
//! This is the single source of truth for how Layer 1 bytecode blocks map to
//! Layer 3 circuit inputs/outputs. The C++ bridge (`ms_sgm_bridge.cpp`) mirrors
//! this contract.
//!
//! Layout (fixed 64KB block):
//!   [0 .. 64)                  MSGM header
//!   [64 .. 64+payload_len)     instruction records (8B each)
//!   [64 .. 64+256)             I/O window (reserved / fallback)
//!   [192 .. 192+N)             output window (bridge writes circuit outputs)
//!
//! Primary mapping (bytecode-driven):
//!   - LOAD instructions (opcode 0x01) carry 16-bit input words in `arg0`.
//!   - The runtime extracts LOAD.arg0 words in payload order and maps them
//!     little-endian to circuit input bits for the local party.
//!   - Party 1 (ALICE) supplies n1 input bits; party 2 (BOB) supplies n2.
//!   - Circuit outputs (n3 bits) are written to OUTPUT_BYTE_OFFSET as
//!     little-endian packed bits.
//!
//! This keeps compiler output (LOAD words) consistent with runtime extraction.

pub const MSGM_HEADER_SIZE: usize = 64;
pub const MSGM_BLOCK_SIZE: usize = 64 * 1024;
pub const WIRE_IO_OFFSET: usize = MSGM_HEADER_SIZE;
pub const WIRE_IO_BYTES: usize = 256;
pub const OUTPUT_BYTE_OFFSET: usize = WIRE_IO_OFFSET + 128;

pub const OP_LOAD: u8 = 0x01;

/// Demo circuit: circuits/mem_guard_block.txt
/// Bristol header: 375 439 / 32 32 33
pub const MEM_GUARD_N1: usize = 32;
pub const MEM_GUARD_N2: usize = 32;
pub const MEM_GUARD_N3: usize = 33;
pub const MEM_GUARD_CIRCUIT: &str = "circuits/mem_guard_block.txt";

/// Extract little-endian bits from LOAD arg0 words (same rule as bridge).
pub fn load_words_from_payload(block: &[u8]) -> Vec<u16> {
    if block.len() < MSGM_HEADER_SIZE { return Vec::new(); }
    let magic = u32::from_le_bytes(block[0..4].try_into().unwrap());
    if magic != crate::bytecode::MAGIC { return Vec::new(); }
    let payload_len = u32::from_le_bytes(block[12..16].try_into().unwrap()) as usize;
    let instr_count = u16::from_le_bytes(block[16..18].try_into().unwrap()) as usize;
    let mut words = Vec::with_capacity(instr_count);
    let mut off = MSGM_HEADER_SIZE;
    for _ in 0..instr_count {
        if off + 8 > MSGM_HEADER_SIZE + payload_len || off + 8 > block.len() { break; }
        let opcode = block[off];
        if opcode == OP_LOAD {
            let arg0 = u16::from_le_bytes(block[off + 6..off + 8].try_into().unwrap());
            words.push(arg0);
        }
        off += 8;
    }
    words
}

/// Pack LOAD words into nbits (little-endian per word).
pub fn words_to_bits(words: &[u16], nbits: usize) -> Vec<bool> {
    let mut out = vec![false; nbits];
    for bit in 0..nbits {
        let wi = bit / 16;
        let bi = bit % 16;
        if wi >= words.len() { break; }
        out[bit] = ((words[wi] >> bi) & 1) != 0;
    }
    out
}

/// Read circuit output bits written by bridge.
pub fn read_output_bits(block: &[u8], nbits: usize) -> Vec<bool> {
    let mut out = vec![false; nbits];
    for bit in 0..nbits {
        let byte = OUTPUT_BYTE_OFFSET + bit / 8;
        let b = bit % 8;
        if byte >= block.len() { break; }
        out[bit] = ((block[byte] >> b) & 1) != 0;
    }
    out
}

/// Pack a u32 into 2 LOAD-word values (little-endian 16-bit chunks).
pub fn u32_to_load_words(v: u32) -> [u16; 2] {
    [(v & 0xFFFF) as u16, ((v >> 16) & 0xFFFF) as u16]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{build_block, Instruction, OpCode};

    #[test]
    fn load_words_roundtrip_for_mem_guard() {
        let v: u32 = 0xDEAD_BEEF;
        let words = u32_to_load_words(v);
        let ins = vec![
            Instruction { opcode: OpCode::Load as u8, domain: 0, batch_id: 0, dst_wire: 0, arg0: words[0] },
            Instruction { opcode: OpCode::Load as u8, domain: 0, batch_id: 0, dst_wire: 1, arg0: words[1] },
            Instruction { opcode: OpCode::Nop as u8, domain: 0, batch_id: 0, dst_wire: 0, arg0: 0 },
        ];
        let block = build_block(7, &ins, true);
        let got_words = load_words_from_payload(&block);
        assert_eq!(got_words, vec![words[0], words[1]]);
        let bits = words_to_bits(&got_words, 32);
        // little-endian bit mapping
        for i in 0..32 {
            assert_eq!(bits[i], ((v >> i) & 1) == 1, "bit {i}");
        }
    }
}
