//! Layer 1 interface: streaming micro-bytecode block format.
//!
//! The compiler/frontend emits fixed-size 64 KB blocks. The host streams them
//! sequentially and reuses a single `StreamingWireBuffer` (O(1) memory).
//!
//! See `docs/bytecode-format.md` for the format specification.

use crate::memory::WIRE_BUFFER_SIZE;
use std::io::{self, Read};
use thiserror::Error;

pub const MAGIC: u32 = 0x4D53_474D; // "MSGM"
pub const VERSION_V1: u16 = 0x0001;
pub const HEADER_SIZE: usize = 64;
pub const FLAG_HAS_MAC: u16 = 0b0000_0001;
pub const FLAG_LAST_BLOCK: u16 = 0b0000_0010;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    GarbledCircuit = 0,
    SecretSharing = 1,
}

impl Domain {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::GarbledCircuit),
            1 => Some(Self::SecretSharing),
            _ => None,
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    Load = 0x01,
    Store = 0x02,
    Xor = 0x03,
    And = 0x04,
    Add = 0x10,
    Mul = 0x11,
    CmpEq = 0x20,
    BatchBegin = 0x30,
    BatchEnd = 0x31,
    RevealMac = 0xFE,
    Nop = 0xFF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instruction {
    pub opcode: u8,
    pub domain: u8,
    pub batch_id: u16,
    pub dst_wire: u16,
    pub arg0: u16,
}

impl Instruction {
    pub const SIZE: usize = 8;

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < Self::SIZE {
            return None;
        }
        Some(Self {
            opcode: bytes[0],
            domain: bytes[1],
            batch_id: u16::from_le_bytes([bytes[2], bytes[3]]),
            dst_wire: u16::from_le_bytes([bytes[4], bytes[5]]),
            arg0: u16::from_le_bytes([bytes[6], bytes[7]]),
        })
    }

    pub fn encode(&self, out: &mut [u8]) {
        assert!(out.len() >= Self::SIZE);
        out[0] = self.opcode;
        out[1] = self.domain;
        out[2..4].copy_from_slice(&self.batch_id.to_le_bytes());
        out[4..6].copy_from_slice(&self.dst_wire.to_le_bytes());
        out[6..8].copy_from_slice(&self.arg0.to_le_bytes());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockHeader {
    pub magic: u32,
    pub version: u16,
    pub flags: u16,
    pub block_id: u32,
    pub payload_len: u32,
    pub instr_count: u16,
    pub batch_count: u16,
    pub crc32: u32,
}

#[derive(Debug, Error)]
pub enum BytecodeError {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("bad magic: {0:#x}")]
    BadMagic(u32),
    #[error("unsupported version: {0:#x}")]
    BadVersion(u16),
    #[error("payload length {payload_len} exceeds block capacity {capacity}")]
    PayloadTooLarge { payload_len: u32, capacity: usize },
    #[error("unexpected EOF while reading block")]
    UnexpectedEof,
}

impl BlockHeader {
    pub fn decode(buf: &[u8]) -> Result<Self, BytecodeError> {
        if buf.len() < HEADER_SIZE {
            return Err(BytecodeError::UnexpectedEof);
        }
        let magic = u32::from_le_bytes(buf[0..4].try_into().unwrap());
        if magic != MAGIC {
            return Err(BytecodeError::BadMagic(magic));
        }
        let version = u16::from_le_bytes(buf[4..6].try_into().unwrap());
        if version != VERSION_V1 {
            return Err(BytecodeError::BadVersion(version));
        }
        let payload_len = u32::from_le_bytes(buf[12..16].try_into().unwrap());
        let capacity = (WIRE_BUFFER_SIZE - HEADER_SIZE) as u32;
        if payload_len > capacity {
            return Err(BytecodeError::PayloadTooLarge {
                payload_len,
                capacity: WIRE_BUFFER_SIZE - HEADER_SIZE,
            });
        }
        Ok(Self {
            magic,
            version,
            flags: u16::from_le_bytes(buf[6..8].try_into().unwrap()),
            block_id: u32::from_le_bytes(buf[8..12].try_into().unwrap()),
            payload_len,
            instr_count: u16::from_le_bytes(buf[16..18].try_into().unwrap()),
            batch_count: u16::from_le_bytes(buf[18..20].try_into().unwrap()),
            crc32: u32::from_le_bytes(buf[20..24].try_into().unwrap()),
        })
    }

    pub fn encode(&self, out: &mut [u8]) {
        assert!(out.len() >= HEADER_SIZE);
        out.fill(0);
        out[0..4].copy_from_slice(&self.magic.to_le_bytes());
        out[4..6].copy_from_slice(&self.version.to_le_bytes());
        out[6..8].copy_from_slice(&self.flags.to_le_bytes());
        out[8..12].copy_from_slice(&self.block_id.to_le_bytes());
        out[12..16].copy_from_slice(&self.payload_len.to_le_bytes());
        out[16..18].copy_from_slice(&self.instr_count.to_le_bytes());
        out[18..20].copy_from_slice(&self.batch_count.to_le_bytes());
        out[20..24].copy_from_slice(&self.crc32.to_le_bytes());
    }

    pub fn is_last(&self) -> bool {
        self.flags & FLAG_LAST_BLOCK != 0
    }
}

/// Reads fixed-size 64KB blocks from a stream into a caller-provided buffer.
///
/// This enforces the O(1) contract: the caller passes the same buffer each time.
pub struct BlockReader<R: Read> {
    inner: R,
    finished: bool,
}

impl<R: Read> BlockReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            finished: false,
        }
    }

    /// Reads the next full 64KB block. Returns Ok(false) on clean EOF.
    pub fn read_into(&mut self, buf: &mut [u8; WIRE_BUFFER_SIZE]) -> Result<bool, BytecodeError> {
        if self.finished {
            return Ok(false);
        }
        let mut read_total = 0usize;
        while read_total < WIRE_BUFFER_SIZE {
            let n = self.inner.read(&mut buf[read_total..])?;
            if n == 0 {
                if read_total == 0 {
                    self.finished = true;
                    return Ok(false);
                }
                return Err(BytecodeError::UnexpectedEof);
            }
            read_total += n;
        }
        // Validate header eagerly so bad blocks never reach the crypto engine.
        let _hdr = BlockHeader::decode(buf)?;
        Ok(true)
    }
}

/// Helper to construct a minimal valid block (useful for tests/harnesses).
pub fn build_block(block_id: u32, instructions: &[Instruction], last: bool) -> [u8; WIRE_BUFFER_SIZE] {
    let mut block = [0u8; WIRE_BUFFER_SIZE];
    build_block_into(&mut block, block_id, instructions, last);
    block
}

/// Build a block directly into an existing buffer (avoids extra allocation/copy).
pub fn build_block_into(
    out: &mut [u8],
    block_id: u32,
    instructions: &[Instruction],
    last: bool,
) {
    assert!(out.len() >= WIRE_BUFFER_SIZE);
    out[..WIRE_BUFFER_SIZE].fill(0);
    let payload_len = (instructions.len() * Instruction::SIZE) as u32;
    let header = BlockHeader {
        magic: MAGIC,
        version: VERSION_V1,
        flags: if last { FLAG_LAST_BLOCK } else { 0 } | FLAG_HAS_MAC,
        block_id,
        payload_len,
        instr_count: instructions.len() as u16,
        batch_count: 0,
        crc32: 0,
    };
    header.encode(&mut out[..HEADER_SIZE]);
    let mut off = HEADER_SIZE;
    for ins in instructions {
        ins.encode(&mut out[off..off + Instruction::SIZE]);
        off += Instruction::SIZE;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let h = BlockHeader {
            magic: MAGIC,
            version: VERSION_V1,
            flags: FLAG_HAS_MAC | FLAG_LAST_BLOCK,
            block_id: 7,
            payload_len: 16,
            instr_count: 2,
            batch_count: 1,
            crc32: 0,
        };
        let mut buf = [0u8; HEADER_SIZE];
        h.encode(&mut buf);
        let decoded = BlockHeader::decode(&buf).unwrap();
        assert_eq!(h, decoded);
        assert!(decoded.is_last());
    }

    #[test]
    fn block_reader_streams_fixed_blocks() {
        let ins = [Instruction {
            opcode: OpCode::Nop as u8,
            domain: 0,
            batch_id: 0,
            dst_wire: 0,
            arg0: 0,
        }];
        let b0 = build_block(0, &ins, false);
        let b1 = build_block(1, &ins, true);
        let mut stream = Vec::new();
        stream.extend_from_slice(&b0);
        stream.extend_from_slice(&b1);

        let mut reader = BlockReader::new(&stream[..]);
        let mut buf = [0u8; WIRE_BUFFER_SIZE];
        assert!(reader.read_into(&mut buf).unwrap());
        assert_eq!(BlockHeader::decode(&buf).unwrap().block_id, 0);
        assert!(reader.read_into(&mut buf).unwrap());
        assert_eq!(BlockHeader::decode(&buf).unwrap().block_id, 1);
        assert!(!reader.read_into(&mut buf).unwrap());
    }
}
