use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;

/// Generic adaptor: pack raw bytes as LOAD instructions.
/// Domain choice is simple: data movement uses SS; every 3rd op marked GC to
/// demonstrate hybrid switching (real compiler decides by semantics).
pub fn lower_raw_bytes(bytes: &[u8], batch_id: u16) -> Program {
    let mut p = Program::new();
    let mut wires = WireAllocator::default();

    for (i, chunk) in bytes.chunks(2).enumerate() {
        let mut v = [0u8; 2];
        v[..chunk.len()].copy_from_slice(chunk);
        let arg0 = u16::from_le_bytes(v);
        let domain = if i % 3 == 0 { Domain::Gc } else { Domain::Ss };
        let w = wires.alloc();
        p.push(Instr::new(Op::Load, domain, batch_id, w, arg0));
        // release early to demonstrate recycling/liveness
        if i % 4 == 0 {
            wires.release(w);
        }
    }

    // Terminal integrity boundary placeholder
    p.push(Instr::new(Op::RevealMac, Domain::Gc, batch_id, 0, 0));
    p
}
