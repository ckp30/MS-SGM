use crate::ir::{Instr, Program, FLAG_HAS_MAC, FLAG_LAST_BLOCK, HEADER_SIZE, INSTR_SIZE, MAGIC, VERSION_V1, WIRE_BUFFER_SIZE};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("program too large for a single block: {instr_count} instructions")]
    TooManyInstructions { instr_count: usize },
    #[error("invalid input: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Copy)]
pub struct BlockConfig {
    pub has_mac: bool,
}

impl Default for BlockConfig {
    fn default() -> Self {
        Self { has_mac: true }
    }
}

/// Reserve tail region for runtime wire slots (values+macs+output = 24KB).
/// Keeps compiler output consistent with runtime executor layout.
pub const EXEC_WIRE_REGION_BYTES: usize = 24 * 1024;

pub fn max_instr_per_block() -> usize {
    (WIRE_BUFFER_SIZE - HEADER_SIZE - EXEC_WIRE_REGION_BYTES) / INSTR_SIZE
}

fn encode_header(out: &mut [u8], block_id: u32, payload_len: u32, instr_count: u16, batch_count: u16, last: bool, has_mac: bool) {
    out[..HEADER_SIZE].fill(0);
    let mut flags = 0u16;
    if has_mac { flags |= FLAG_HAS_MAC; }
    if last { flags |= FLAG_LAST_BLOCK; }
    out[0..4].copy_from_slice(&MAGIC.to_le_bytes());
    out[4..6].copy_from_slice(&VERSION_V1.to_le_bytes());
    out[6..8].copy_from_slice(&flags.to_le_bytes());
    out[8..12].copy_from_slice(&block_id.to_le_bytes());
    out[12..16].copy_from_slice(&payload_len.to_le_bytes());
    out[16..18].copy_from_slice(&instr_count.to_le_bytes());
    out[18..20].copy_from_slice(&batch_count.to_le_bytes());
    // crc32 left as 0
}

fn count_batches(instrs: &[Instr]) -> u16 {
    let mut max_id: Option<u16> = None;
    for ins in instrs {
        max_id = Some(max_id.map_or(ins.batch_id, |m| m.max(ins.batch_id)));
    }
    max_id.map(|m| m.saturating_add(1)).unwrap_or(0)
}

/// Pack a program into one or more fixed 64KB blocks.
pub fn pack_program(program: &Program, cfg: &BlockConfig) -> Result<Vec<[u8; WIRE_BUFFER_SIZE]>, EncodeError> {
    let cap = max_instr_per_block();
    if cap == 0 {
        return Err(EncodeError::Invalid("block has no payload capacity".into()));
    }

    let chunks: Vec<&[Instr]> = if program.instrs.is_empty() {
        vec![&[][..]]
    } else {
        program.instrs.chunks(cap).collect()
    };

    let mut blocks = Vec::with_capacity(chunks.len());
    for (idx, chunk) in chunks.iter().enumerate() {
        let mut block = [0u8; WIRE_BUFFER_SIZE];
        let payload_len = (chunk.len() * INSTR_SIZE) as u32;
        let instr_count = chunk.len() as u16;
        let batch_count = count_batches(chunk);
        let last = idx + 1 == chunks.len();
        encode_header(&mut block, idx as u32, payload_len, instr_count, batch_count, last, cfg.has_mac);
        let mut off = HEADER_SIZE;
        for ins in *chunk {
            ins.encode(&mut block[off..off + INSTR_SIZE]);
            off += INSTR_SIZE;
        }
        blocks.push(block);
    }
    Ok(blocks)
}
