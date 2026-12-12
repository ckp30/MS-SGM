//! Protobuf adapter (v1: schema-driven, deterministic).
//!
//! v1 implementation accepts a materialized message as JSON object plus an explicit
//! proto-like schema (field tag/name/type). This keeps the adapter dependency-free
//! and deterministic while preserving the same lowering contract.
//!
//! Canonicalization rules (v1):
//! - fields are ordered by tag ascending (proto field number order)
//! - unknown JSON fields are rejected unless schema allows (default: reject)
//! - map/oneof not supported in v1 (explicit error)
//!
//! Extension point: add binary `.pb` decoding via `prost-reflect` (descriptor set +
//! dynamic message) behind an extra dep; feed the decoded field map into the same
//! `lower_*` path.

use crate::adapters::mapping::{DomainPolicy, InputLayout};
use crate::adapters::types::{hex_encode, AdapterError, AdapterManifest, AdapterMode, AdapterOutput, LowerCtx};
use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ProtoSchema {
    #[serde(default)]
    pub package: String,
    pub message: String,
    pub fields: Vec<ProtoField>,
    #[serde(default)]
    pub reject_unknown_fields: bool, // default false => reject (safer); set true explicitly to ignore
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ProtoField {
    pub tag: u32,
    pub name: String,
    pub r#type: ProtoType,
    #[serde(default)]
    pub nullable: bool,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProtoType { Bool, U32, U64, I32, I64, U16, Bytes, Utf8 }

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ProtoMapping {
    pub mode: AdapterMode,
    #[serde(default)]
    pub domain_policy: Option<DomainPolicy>,
    pub input_layout: Option<InputLayout>,
    #[serde(default)]
    pub load_fields: Vec<String>, // by field name
    #[serde(default)]
    pub comparisons: Vec<ProtoCompare>,
    #[serde(default)]
    pub pack_fields: Vec<String>,
}
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct ProtoCompare { pub op: String, pub field: String, pub const_u64: Option<u64>, pub const_utf8: Option<String>, pub const_bool: Option<bool> }

fn validate_mapping(fields: &[ProtoField], mapping: &ProtoMapping, ctx: &LowerCtx) -> Result<(), AdapterError> {
    crate::adapters::types::validate_mode(mapping.mode, ctx.mode)?;
    let names: std::collections::BTreeSet<_> = fields.iter().map(|f| f.name.clone()).collect();
    let check_list = |list: &[String], label: &str| -> Result<(), AdapterError> {
        let mut seen = std::collections::BTreeSet::new();
        for n in list { if !names.contains(n) { return Err(AdapterError::Mapping(format!("{label} references unknown field '{n}'"))); } if !seen.insert(n.clone()) { return Err(AdapterError::Mapping(format!("{label} contains duplicate field '{n}'"))); } }
        Ok(())
    };
    check_list(&mapping.load_fields, "load_fields")?;
    check_list(&mapping.pack_fields, "pack_fields")?;
    for c in &mapping.comparisons { if !names.contains(&c.field) { return Err(AdapterError::Mapping(format!("comparison references unknown field '{}'", c.field))); } match c.op.to_ascii_lowercase().as_str() { "cmp_eq"|"cmpeq" => {}, other => return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'"))) } }
    if ctx.mode == AdapterMode::CircuitInput && mapping.input_layout.is_none() && ctx.input_layout.is_none() { return Err(AdapterError::Mapping("circuit-input mode requires input_layout".into())); }
    Ok(())
}

pub fn lower_protobuf<R: Read>(mut r: R, schema: ProtoSchema, mapping: ProtoMapping, ctx: &LowerCtx) -> Result<AdapterOutput, AdapterError> {
    let mut raw = Vec::new();
    r.read_to_end(&mut raw)?;
    if raw.len() > ctx.limits.max_input_bytes { return Err(AdapterError::Limit(format!("input {} bytes exceeds max_input_bytes {}", raw.len(), ctx.limits.max_input_bytes))); }
    let input_commitment_hex = sha256_hex(&raw);

    if schema.fields.is_empty() { return Err(AdapterError::Schema("schema.fields must not be empty".into())); }
    let mut seen_tags = std::collections::BTreeSet::new();
    let mut seen_names = std::collections::BTreeSet::new();
    for f in &schema.fields {
        if f.tag == 0 { return Err(AdapterError::Schema(format!("field '{}' has invalid tag 0", f.name))); }
        if !seen_tags.insert(f.tag) { return Err(AdapterError::Schema(format!("duplicate tag {}", f.tag))); }
        if !seen_names.insert(f.name.clone()) { return Err(AdapterError::Schema(format!("duplicate field name '{}'", f.name))); }
        if let Some(max)=f.max_bytes { if max > ctx.limits.max_field_bytes { return Err(AdapterError::Limit(format!("schema max_bytes for '{}' exceeds limit {}", f.name, ctx.limits.max_field_bytes))); } }
    }
    let mut canon_fields = schema.fields.clone();
    canon_fields.sort_by_key(|f| f.tag); // canonical proto tag order
    validate_mapping(&canon_fields, &mapping, ctx)?;

    let v: serde_json::Value = serde_json::from_slice(&raw)?;
    let obj = v.as_object().ok_or_else(|| AdapterError::InvalidInput("protobuf v1 input must be a JSON object (materialized message)".into()))?;

    // reject unknown fields by default
    for k in obj.keys() {
        if !seen_names.contains(k) {
            if schema.reject_unknown_fields { /* ignore */ } else {
                return Err(AdapterError::InvalidInput(format!("unknown field '{k}' (not in schema); set reject_unknown_fields=true to ignore explicitly")));
            }
        }
    }

    // build row in canonical tag order
    let mut row: Vec<String> = Vec::new();
    let mut field_order: Vec<String> = Vec::new();
    for f in &canon_fields {
        let cell_v = obj.get(&f.name);
        let cell = match cell_v {
            None | Some(serde_json::Value::Null) => {
                if f.nullable { String::new() } else { return Err(AdapterError::InvalidInput(format!("missing/non-nullable field '{}'", f.name))); }
            }
            Some(v) => json_to_cell(v, f)?,
        };
        validate_cell(&cell, f, ctx.limits.max_field_bytes)?;
        field_order.push(f.name.clone());
        row.push(cell);
    }

    let schema_hash_hex = schema_hash(&schema, &mapping, &canon_fields)?;
    let mut p = Program::new();
    let mut wires = WireAllocator::default();
    match ctx.mode {
        AdapterMode::CircuitInput => lower_circuit_input(&canon_fields, &mapping, &row, &mut p, &mut wires, ctx)?,
        AdapterMode::Semantic => lower_semantic(&canon_fields, &mapping, &row, &mut p, &mut wires, ctx)?,
    }

    let mut source = BTreeMap::new();
    source.insert("format".into(), "protobuf-json-v1".into());
    source.insert("message".into(), format!("{}.{}", schema.package, schema.message));
    let mut notes = vec![
        "canonical=tag_order_ascending".into(),
        "input_form=json-object(materialized);binary_pb=todo(prost-reflect+descriptor-set)".into(),
        "normalization=numbers=plain_decimal;json_scalars_only".into(),
        "streaming=buffered_with_limits (input fully read; single message buffered; limits enforced)".into(),
    ];
    if ctx.mode == AdapterMode::Semantic { notes.push("semantic_mode=experimental (IR v1 lacks explicit lhs/rhs compare operands; circuit-input is runtime-contract path)".into()); }
    let manifest = AdapterManifest {
        adapter: "protobuf".into(),
        adapter_version: 1,
        mode: ctx.mode,
        source,
        schema_hash_hex,
        input_commitment_hex,
        record_count: 1,
        field_order,
        domain_policy: mapping.domain_policy.clone().or(ctx.domain_policy.clone()),
        input_layout: mapping.input_layout.clone().or(ctx.input_layout.clone()),
        notes,
    };
    Ok(AdapterOutput { program: p, manifest })
}

fn json_to_cell(v: &serde_json::Value, f: &ProtoField) -> Result<String, AdapterError> {
    Ok(match v {
        serde_json::Value::Bool(b) => if *b { "true".into() } else { "false".into() },
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        _ => return Err(AdapterError::InvalidInput(format!("field '{}' must be scalar (bool/number/string)", f.name))),
    })
}
fn validate_cell(cell: &str, f: &ProtoField, max_field_bytes: usize) -> Result<(), AdapterError> {
    if cell.is_empty() && f.nullable { return Ok(()); }
    if cell.is_empty() && !matches!(f.r#type, ProtoType::Utf8 | ProtoType::Bytes) && !f.nullable {
        return Err(AdapterError::InvalidInput(format!("empty value for non-nullable field '{}'", f.name)));
    }
    if cell.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' exceeds max_field_bytes", f.name))); }
    if let Some(max) = f.max_bytes {
        let byte_len = match f.r#type { ProtoType::Utf8 => cell.as_bytes().len(), ProtoType::Bytes => decode_bytes_len(cell)?, _ => cell.as_bytes().len() };
        if byte_len > max { return Err(AdapterError::Limit(format!("field '{}' exceeds schema max_bytes {}", f.name, max))); }
    }
    Ok(())
}
fn decode_bytes_len(cell: &str) -> Result<usize, AdapterError> {
    if let Some(hex) = cell.strip_prefix("0x").or_else(|| cell.strip_prefix("0X")) {
        if hex.len() % 2 != 0 { return Err(AdapterError::InvalidInput("hex bytes must have even length".into())); }
        Ok(hex.len()/2)
    } else { Ok(cell.as_bytes().len()) }
}

fn lower_circuit_input(fields: &[ProtoField], mapping: &ProtoMapping, row: &[String], p: &mut Program, wires: &mut WireAllocator, ctx: &LowerCtx) -> Result<(), AdapterError> {
    let layout = mapping.input_layout.as_ref().or(ctx.input_layout.as_ref()).ok_or_else(|| AdapterError::Mapping("circuit-input mode requires input_layout".into()))?;
    let pack_fields: Vec<String> = if mapping.pack_fields.is_empty() { fields.iter().map(|f| f.name.clone()).collect() } else { mapping.pack_fields.clone() };
    let mut words: Vec<u16> = Vec::new();
    for name in &pack_fields { let (f, cell) = field_and_cell(fields, row, name)?; encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?; }
    let total_bits = (words.len() as u64) * 16;
    if total_bits > layout.n1 as u64 { return Err(AdapterError::Layout(format!("input uses {} bits but layout.n1 allows {} bits", total_bits, layout.n1))); }
    for (i, wval) in words.iter().enumerate() { let _=wires.alloc(); p.push(Instr::new(Op::Load, Domain::Gc, ctx.batch_id, i as u16, *wval)); }
    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn lower_semantic(fields: &[ProtoField], mapping: &ProtoMapping, row: &[String], p: &mut Program, wires: &mut WireAllocator, ctx: &LowerCtx) -> Result<(), AdapterError> {
    let policy = mapping.domain_policy.clone().or(ctx.domain_policy.clone()).unwrap_or_default();
    let load_fields: Vec<String> = if mapping.load_fields.is_empty() { fields.iter().map(|f| f.name.clone()).collect() } else { mapping.load_fields.clone() };
    let batch = ctx.batch_id;
    let mut field_wire: BTreeMap<String, u16> = BTreeMap::new();
    for name in &load_fields {
        let (f, cell) = field_and_cell(fields, row, name)?;
        let domain = policy.domain_for(name);
        let mut words = Vec::new(); encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?; if words.is_empty() { words.push(0); }
        let base = wires.alloc(); field_wire.insert(name.clone(), base);
        for (k, wval) in words.iter().enumerate() { let dst = if k==0 { base } else { wires.alloc() }; p.push(Instr::new(Op::Load, domain, batch, dst, *wval)); if k!=0 { wires.release(dst); } }
    }
    for cmp in &mapping.comparisons {
        let (f, _) = field_and_cell(fields, row, &cmp.field)?;
        let _lhs = *field_wire.get(&cmp.field).ok_or_else(|| AdapterError::Mapping(format!("comparison references unloaded field '{}'", cmp.field)))?;
        let rhs = encode_compare_const(cmp, f)?; let dst = wires.alloc();
        match cmp.op.to_ascii_lowercase().as_str() { "cmp_eq"|"cmpeq" => p.push(Instr::new(Op::CmpEq, Domain::Gc, batch, dst, rhs)), other => return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'"))) }
        wires.release(dst);
    }
    for (_, w) in field_wire { wires.release(w); }
    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn field_and_cell<'a>(fields: &'a [ProtoField], row: &'a [String], name: &str) -> Result<(&'a ProtoField, &'a str), AdapterError> {
    let pos = fields.iter().position(|f| f.name == name).ok_or_else(|| AdapterError::Mapping(format!("unknown field '{name}'")))?;
    Ok((&fields[pos], row.get(pos).ok_or_else(|| AdapterError::InvalidInput(format!("row missing field '{name}'")))?.as_str()))
}

fn encode_field_to_words(cell: &str, f: &ProtoField, out: &mut Vec<u16>, max_field_bytes: usize) -> Result<(), AdapterError> {
    if cell.is_empty() && f.nullable { out.push(0); return Ok(()); }
    match f.r#type {
        ProtoType::Bool => out.push(parse_bool(cell)? as u16),
        ProtoType::U16 => out.push(parse_u64(cell, u16::MAX as u64)? as u16),
        ProtoType::U32 => { let v = parse_u64(cell, u32::MAX as u64)? as u32; out.push((v & 0xFFFF) as u16); out.push(((v>>16) & 0xFFFF) as u16); }
        ProtoType::U64 => { let v = parse_u64_full(cell)?; for k in 0..4 { out.push(((v >> (16*k)) & 0xFFFF) as u16); } }
        ProtoType::I32 => { let v = parse_i64(cell, i32::MIN as i64, i32::MAX as i64)? as i32 as u32; out.push((v & 0xFFFF) as u16); out.push(((v>>16) & 0xFFFF) as u16); }
        ProtoType::I64 => { let v: i64 = cell.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid i64 for '{}'", f.name)))?; let uv=v as u64; for k in 0..4 { out.push(((uv>>(16*k)) & 0xFFFF) as u16); } }
        ProtoType::Bytes => { let bytes = parse_bytes(cell)?; if bytes.len()>max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); } push_bytes_le_words(&bytes, out); }
        ProtoType::Utf8 => { let bytes = cell.as_bytes(); if bytes.len()>max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); } push_bytes_le_words(bytes, out); }
    }
    Ok(())
}
fn push_bytes_le_words(bytes: &[u8], out: &mut Vec<u16>) { if bytes.is_empty(){ out.push(0); return; } for ch in bytes.chunks(2){ let mut b=[0u8;2]; b[..ch.len()].copy_from_slice(ch); out.push(u16::from_le_bytes(b)); } }
fn parse_bool(cell:&str)->Result<bool,AdapterError>{ match cell.trim().to_ascii_lowercase().as_str(){ "true"|"1"|"yes"=>Ok(true),"false"|"0"|"no"=>Ok(false), _=>Err(AdapterError::InvalidInput(format!("invalid bool '{cell}'"))) } }
fn ensure_plain_decimal(s:&str,signed:bool)->Result<(),AdapterError>{ let bytes=s.as_bytes(); if bytes.is_empty(){ return Err(AdapterError::InvalidInput("empty numeric value".into())); } let start=if signed && bytes[0]==b'-' {1}else{0}; if start==bytes.len() || bytes[start..].iter().any(|b| !b.is_ascii_digit()) { return Err(AdapterError::InvalidInput(format!("non-canonical numeric value '{s}' (expected plain decimal digits)"))); } Ok(()) }
fn parse_u64(cell:&str,max:u64)->Result<u64,AdapterError>{ let s=cell.trim(); ensure_plain_decimal(s,false)?; let v:u64=s.parse().map_err(|_|AdapterError::InvalidInput(format!("invalid unsigned int '{cell}'")))?; if v>max { return Err(AdapterError::InvalidInput(format!("value {v} out of range (max {max})"))); } Ok(v) }
fn parse_u64_full(cell:&str)->Result<u64,AdapterError>{ let s=cell.trim(); ensure_plain_decimal(s,false)?; s.parse().map_err(|_|AdapterError::InvalidInput(format!("invalid u64 '{cell}'"))) }
fn parse_i64(cell:&str,min:i64,max:i64)->Result<i64,AdapterError>{ let s=cell.trim(); ensure_plain_decimal(s,true)?; let v:i64=s.parse().map_err(|_|AdapterError::InvalidInput(format!("invalid signed int '{cell}'")))?; if v<min||v>max { return Err(AdapterError::InvalidInput(format!("value {v} out of range ({min}..{max})"))); } Ok(v) }
fn parse_bytes(cell:&str)->Result<Vec<u8>,AdapterError>{ if let Some(hex)=cell.strip_prefix("0x").or_else(||cell.strip_prefix("0X")){ if hex.len()%2!=0 { return Err(AdapterError::InvalidInput("hex bytes must have even length".into())); } let mut out=Vec::with_capacity(hex.len()/2); let bytes=hex.as_bytes(); let mut i=0; while i<bytes.len(){ out.push((decode_nibble(bytes[i])?<<4)|decode_nibble(bytes[i+1])?); i+=2; } Ok(out) } else { Ok(cell.as_bytes().to_vec()) } }
fn decode_nibble(b:u8)->Result<u8,AdapterError>{ match b { b'0'..=b'9'=>Ok(b-b'0'), b'a'..=b'f'=>Ok(b-b'a'+10), b'A'..=b'F'=>Ok(b-b'A'+10), _=>Err(AdapterError::InvalidInput("invalid hex digit".into())) } }
fn encode_compare_const(cmp:&ProtoCompare,f:&ProtoField)->Result<u16,AdapterError>{ if let Some(b)=cmp.const_bool { return Ok(b as u16); } if let Some(v)=cmp.const_u64 { if v>u16::MAX as u64 { return Err(AdapterError::Mapping("const_u64 too large for v1 immediate compare (max u16)".into())); } return Ok(v as u16); } if let Some(s)=&cmp.const_utf8 { let mut words=Vec::new(); push_bytes_le_words(s.as_bytes(), &mut words); if words.len()!=1 { return Err(AdapterError::Mapping(format!("const_utf8 for field '{}' must encode to exactly 1 LE word in v1 (got {} words)", f.name, words.len()))); } return Ok(words[0]); } Err(AdapterError::Mapping(format!("comparison for field '{}' missing constant", cmp.field))) }
fn sha256_hex(bytes:&[u8])->String{ let mut h=Sha256::new(); h.update(bytes); hex_encode(&h.finalize()) }
fn schema_hash(schema:&ProtoSchema, mapping:&ProtoMapping, canon_fields:&[ProtoField])->Result<String,AdapterError>{
    #[derive(serde::Serialize)] struct Canonical<'a> { schema: &'a ProtoSchema, canon_fields: &'a [ProtoField], mapping: &'a ProtoMapping }
    Ok(sha256_hex(&serde_json::to_vec(&Canonical { schema, canon_fields, mapping })?))
}
