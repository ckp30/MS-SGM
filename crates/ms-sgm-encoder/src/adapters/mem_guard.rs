use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;

/// Circuit contract for `circuits/mem_guard_block.txt` (Bristol).
/// n1 = 32 (ALICE input bits), n2 = 32 (BOB input bits), n3 = 33 (output bits).
pub const MEM_GUARD_CIRCUIT: &str = "circuits/mem_guard_block.txt";
pub const MEM_GUARD_N1: usize = 32;
pub const MEM_GUARD_N2: usize = 32;
pub const MEM_GUARD_N3: usize = 33;

/// Lower a 32-bit guard value into a mem_guard-compatible bytecode program.
///
/// Runtime mapping contract (shared with C++ bridge):
/// - The bridge extracts LOAD.arg0 words in payload order and maps them
///   little-endian to circuit input bits for the local party.
/// - Therefore we emit exactly two LOAD instructions carrying the 32-bit value
///   as 16-bit little-endian words, targeting wire slots 0..1.
///
/// The same program shape is valid for ALICE or BOB (each side supplies their
/// own private 32-bit input; the peer input is provided via the 2PC protocol).
pub fn lower_mem_guard_u32(value: u32, batch_id: u16) -> Program {
    let mut p = Program::new();
    let mut wires = WireAllocator::default();

    let lo = (value & 0xFFFF) as u16;
    let hi = ((value >> 16) & 0xFFFF) as u16;

    let w0 = wires.alloc(); // slot 0
    let w1 = wires.alloc(); // slot 1
    p.push(Instr::new(Op::Load, Domain::Gc, batch_id, w0, lo));
    p.push(Instr::new(Op::Load, Domain::Gc, batch_id, w1, hi));

    // Explicit MAC/reveal boundary for the guard evaluation.
    p.push(Instr::new(Op::RevealMac, Domain::Gc, batch_id, 0, 0));

    wires.release(w0);
    wires.release(w1);
    p
}

/// Lower two 32-bit values (alice, bob) into a single-block demo program.
/// This is useful for local/stub testing where one side's buffer carries both
/// logical fields in the instruction stream. The runtime maps the first N bits
/// (from LOAD words in order) to the local party's circuit input.
pub fn lower_mem_guard_pair(local_value: u32, batch_id: u16) -> Program {
    lower_mem_guard_u32(local_value, batch_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::pack_program;
    use crate::ir::{HEADER_SIZE, INSTR_SIZE, Op, WIRE_BUFFER_SIZE};

    #[test]
    fn mem_guard_emits_load_words_consistent_with_runtime() {
        let v: u32 = 0xDEAD_BEEF;
        let p = lower_mem_guard_u32(v, 0);
        let blocks = pack_program(&p, &crate::block::BlockConfig::default()).unwrap();
        assert_eq!(blocks.len(), 1);
        let b = &blocks[0];
        let payload_len = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        let instr_count = u16::from_le_bytes(b[16..18].try_into().unwrap()) as usize;
        let mut words = Vec::new();
        let mut off = HEADER_SIZE;
        for _ in 0..instr_count {
            if off + INSTR_SIZE > HEADER_SIZE + payload_len { break; }
            let op = b[off];
            if op == Op::Load as u8 {
                words.push(u16::from_le_bytes(b[off+6..off+8].try_into().unwrap()));
            }
            off += INSTR_SIZE;
        }
        assert_eq!(words, vec![0xBEEF, 0xDEAD]);
        assert_eq!(b.len(), WIRE_BUFFER_SIZE);
    }
}
