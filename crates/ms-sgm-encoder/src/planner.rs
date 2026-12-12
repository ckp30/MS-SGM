use crate::ir::{Instr, Op, Program};

#[derive(Debug, Clone)]
pub struct PlanConfig {
    pub max_ops_per_batch: usize,
    pub insert_mac_boundary: bool,
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            max_ops_per_batch: 256,
            insert_mac_boundary: true,
        }
    }
}

/// Simple planner:
/// - wraps instruction stream into batches (BATCH_BEGIN/END)
/// - optionally appends REVEAL_MAC before end of final batch
/// This is a minimal Layer-1 planner; domain switching is decided by adapters.
pub fn plan(mut program: Program, cfg: &PlanConfig) -> Program {
    if program.instrs.is_empty() {
        return program;
    }

    // Strip any existing batch markers for simplicity, keep others.
    let body: Vec<Instr> = program
        .instrs
        .drain(..)
        .filter(|i| !matches!(i.op, Op::BatchBegin | Op::BatchEnd))
        .collect();

    let mut out = Program::new();
    let mut batch_id: u16 = 0;
    let mut i = 0usize;
    while i < body.len() {
        let end = (i + cfg.max_ops_per_batch).min(body.len());
        out.push(Instr::new(Op::BatchBegin, body[i].domain, batch_id, 0, 0));
        for mut ins in body[i..end].iter().copied() {
            ins.batch_id = batch_id;
            out.push(ins);
        }
        let is_last = end == body.len();
        if is_last && cfg.insert_mac_boundary {
            // Ensure only one terminal MAC boundary.
            if !matches!(out.instrs.last().map(|x| x.op), Some(Op::RevealMac)) {
                out.push(Instr::new(Op::RevealMac, body[end - 1].domain, batch_id, 0, 0));
            }
        }
        out.push(Instr::new(Op::BatchEnd, body[end - 1].domain, batch_id, 0, 0));
        batch_id = batch_id.saturating_add(1);
        i = end;
    }
    out
}
