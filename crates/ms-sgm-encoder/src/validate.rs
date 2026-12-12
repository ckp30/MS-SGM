use crate::ir::{HEADER_SIZE, INSTR_SIZE, MAGIC, VERSION_V1, WIRE_BUFFER_SIZE};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ValidateError {
    #[error("bad magic {0:#x}")]
    Magic(u32),
    #[error("unsupported version {0:#x}")]
    Version(u16),
    #[error("payload_len {0} exceeds block capacity")]
    PayloadLen(u32),
    #[error("instr_count/payload_len mismatch")]
    CountMismatch,
}

pub fn validate_block(block: &[u8; WIRE_BUFFER_SIZE]) -> Result<(), ValidateError> {
    let magic = u32::from_le_bytes(block[0..4].try_into().unwrap());
    if magic != MAGIC { return Err(ValidateError::Magic(magic)); }
    let version = u16::from_le_bytes(block[4..6].try_into().unwrap());
    if version != VERSION_V1 { return Err(ValidateError::Version(version)); }
    let payload_len = u32::from_le_bytes(block[12..16].try_into().unwrap());
    let instr_count = u16::from_le_bytes(block[16..18].try_into().unwrap());
    let capacity = (WIRE_BUFFER_SIZE - HEADER_SIZE) as u32;
    if payload_len > capacity { return Err(ValidateError::PayloadLen(payload_len)); }
    let expected = instr_count as u32 * INSTR_SIZE as u32;
    if expected > payload_len + (INSTR_SIZE as u32 - 1) && instr_count != 0 {
        // allow payload_len to be exact byte length
    }
    if expected != payload_len && !(payload_len == 0 && instr_count == 0) {
        // be strict for our own generator
        if expected != payload_len { return Err(ValidateError::CountMismatch); }
    }
    Ok(())
}
