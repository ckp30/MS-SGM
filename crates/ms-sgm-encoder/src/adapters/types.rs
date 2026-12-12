use crate::adapters::mapping::{DomainPolicy, InputLayout};
use crate::ir::Program;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("schema error: {0}")]
    Schema(String),
    #[error("mapping error: {0}")]
    Mapping(String),
    #[error("limit exceeded: {0}")]
    Limit(String),
    #[error("layout mismatch: {0}")]
    Layout(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("csv: {0}")]
    Csv(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AdapterMode {
    CircuitInput,
    Semantic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InputLimits {
    pub max_input_bytes: usize,
    pub max_records: u64,
    pub max_fields: usize,
    pub max_field_bytes: usize,
}

impl Default for InputLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 8 * 1024 * 1024,
            max_records: 100_000,
            max_fields: 1024,
            max_field_bytes: 64 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LowerCtx {
    pub batch_id: u16,
    pub mode: AdapterMode,
    pub limits: InputLimits,
    pub input_layout: Option<InputLayout>,
    pub domain_policy: Option<DomainPolicy>,
}

#[derive(Debug, Clone)]
pub struct AdapterOutput {
    pub program: Program,
    pub manifest: AdapterManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterManifest {
    pub adapter: String,
    pub adapter_version: u32,
    pub mode: AdapterMode,
    pub source: BTreeMap<String, String>,
    pub schema_hash_hex: String,
    pub input_commitment_hex: String,
    pub record_count: u64,
    pub field_order: Vec<String>,
    pub domain_policy: Option<DomainPolicy>,
    pub input_layout: Option<InputLayout>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncodingInfo {
    pub instr_count: usize,
    pub blocks: usize,
    pub batch_size: usize,
    pub bytes: usize,
}

impl AdapterManifest {
    pub fn to_json_value(&self, encoding: &EncodingInfo) -> serde_json::Value {
        serde_json::json!({
            "adapter": self.adapter,
            "adapter_version": self.adapter_version,
            "mode": self.mode,
            "source": self.source,
            "schema_hash_hex": self.schema_hash_hex,
            "input_commitment_hex": self.input_commitment_hex,
            "record_count": self.record_count,
            "field_order": self.field_order,
            "domain_policy": self.domain_policy,
            "input_layout": self.input_layout,
            "notes": self.notes,
            "encoding": encoding,
        })
    }
}

pub fn validate_mode(mapping_mode: AdapterMode, ctx_mode: AdapterMode) -> Result<(), AdapterError> {
    if mapping_mode != ctx_mode {
        return Err(AdapterError::Mapping(format!(
            "mode mismatch: mapping declares {:?} but requested {:?}",
            mapping_mode, ctx_mode
        )));
    }
    Ok(())
}

pub fn canonical_bool_note(v: bool) -> &'static str { if v { "true" } else { "false" } }


pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}
