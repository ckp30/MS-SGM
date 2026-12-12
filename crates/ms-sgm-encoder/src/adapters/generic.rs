use crate::ir::{Domain, Instr, Op, Program};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct OpSpec {
    pub op: String,
    #[serde(default = "default_domain")]
    pub domain: String,
    #[serde(default)]
    pub dst: u16,
    #[serde(default)]
    pub arg0: u16,
}
fn default_domain() -> String { "gc".to_string() }

fn parse_op(s: &str) -> Option<Op> {
    Some(match s.to_ascii_lowercase().as_str() {
        "load" => Op::Load,
        "store" => Op::Store,
        "xor" => Op::Xor,
        "and" => Op::And,
        "add" => Op::Add,
        "mul" => Op::Mul,
        "cmpeq" | "cmp_eq" => Op::CmpEq,
        "batch_begin" => Op::BatchBegin,
        "batch_end" => Op::BatchEnd,
        "conv_gc_to_ss" | "gc_to_ss" => Op::ConvGcToSs,
        "conv_ss_to_gc" | "ss_to_gc" => Op::ConvSsToGc,
        "reveal_mac" | "revealmac" => Op::RevealMac,
        "nop" => Op::Nop,
        _ => return None,
    })
}

fn parse_domain(s: &str) -> Domain {
    match s.to_ascii_lowercase().as_str() {
        "ss" | "secret_sharing" | "1" => Domain::Ss,
        _ => Domain::Gc,
    }
}

/// Lower a generic JSON op list into a Program (compiler/lowering path).
pub fn lower_generic_ops(ops: &[OpSpec]) -> Program {
    let mut p = Program::new();
    for o in ops {
        if let Some(op) = parse_op(&o.op) {
            p.push(Instr::new(op, parse_domain(&o.domain), 0, o.dst, o.arg0));
        }
    }
    p
}
