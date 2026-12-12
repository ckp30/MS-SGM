use serde::{Deserialize, Serialize};

pub const WIRE_BUFFER_SIZE: usize = 64 * 1024;
pub const HEADER_SIZE: usize = 64;
pub const INSTR_SIZE: usize = 8;
pub const MAGIC: u32 = 0x4D53_474D; // "MSGM"
pub const VERSION_V1: u16 = 0x0001;
pub const FLAG_HAS_MAC: u16 = 0x0001;
pub const FLAG_LAST_BLOCK: u16 = 0x0002;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Domain {
    Gc = 0, // Garbled Circuits: logic/compare/branch
    Ss = 1, // Secret Sharing: arithmetic/data movement
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Op {
    Load = 0x01,
    Store = 0x02,
    Xor = 0x03,
    And = 0x04,
    Add = 0x10,
    Mul = 0x11,
    CmpEq = 0x20,
    BatchBegin = 0x30,
    BatchEnd = 0x31,
    ConvGcToSs = 0x40,
    ConvSsToGc = 0x41,
    RevealMac = 0xFE,
    Nop = 0xFF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instr {
    pub op: Op,
    pub domain: Domain,
    pub batch_id: u16,
    pub dst_wire: u16,
    pub arg0: u16,
}

impl Instr {
    pub fn new(op: Op, domain: Domain, batch_id: u16, dst_wire: u16, arg0: u16) -> Self {
        Self { op, domain, batch_id, dst_wire, arg0 }
    }

    pub fn encode(&self, out: &mut [u8]) {
        assert!(out.len() >= INSTR_SIZE);
        out[0] = self.op as u8;
        out[1] = self.domain as u8;
        out[2..4].copy_from_slice(&self.batch_id.to_le_bytes());
        out[4..6].copy_from_slice(&self.dst_wire.to_le_bytes());
        out[6..8].copy_from_slice(&self.arg0.to_le_bytes());
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Program {
    pub instrs: Vec<Instr>,
}

impl Program {
    pub fn new() -> Self {
        Self { instrs: Vec::new() }
    }
    pub fn push(&mut self, instr: Instr) {
        self.instrs.push(instr);
    }
    pub fn extend<I: IntoIterator<Item = Instr>>(&mut self, it: I) {
        self.instrs.extend(it);
    }
}
