//! SQL result-set adapter (v1 scope: deterministic table snapshot).
//!
//! This adapter intentionally does NOT execute SQL or connect to a database.
//! It lowers an already-materialized, deterministically-ordered result set
//! (rows + schema) using the same contract as the CSV adapter.
//!
//! Determinism requirements:
//! - caller provides explicit field order (schema.fields)
//! - row order is explicit (`as-is`) or a declared stable sort key (`by-key`)
//! - no nondeterministic SQL functions are evaluated here (pin them upstream and record in manifest)

use crate::adapters::mapping::{DomainPolicy, InputLayout};
use crate::adapters::types::{hex_encode, AdapterError, AdapterManifest, AdapterMode, AdapterOutput, LowerCtx};
use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct SqlSchema {
    #[serde(default = "default_order")]
    pub record_order: RecordOrder,
    #[serde(default = "default_null_policy")]
    pub null_policy: NullPolicy,
    pub fields: Vec<SqlField>,
}
fn default_order() -> RecordOrder { RecordOrder::AsIs }
fn default_null_policy() -> NullPolicy { NullPolicy::Error }

#[derive(Debug, Clone, Deserialize, serde::Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RecordOrder { #[default] AsIs, ByKey(String) }

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NullPolicy { Error, Zero }

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct SqlField {
    pub name: String,
    pub r#type: SqlType,
    #[serde(default)]
    pub nullable: bool,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SqlType { Bool, U8, U16, U32, U64, I16, I32, I64, Bytes, Utf8 }

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct SqlMapping {
    pub mode: AdapterMode,
    #[serde(default)]
    pub domain_policy: Option<DomainPolicy>,
    pub input_layout: Option<InputLayout>,
    #[serde(default)]
    pub load_fields: Vec<String>,
    #[serde(default)]
    pub comparisons: Vec<SqlCompare>,
    #[serde(default)]
    pub pack_fields: Vec<String>,
    #[serde(default = "default_pack_as")]
    pub pack_as: String,
}
fn default_pack_as() -> String { "bytes_le_words".into() }

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct SqlCompare {
    pub op: String,
    pub field: String,
    pub const_u64: Option<u64>,
    pub const_utf8: Option<String>,
    pub const_bool: Option<bool>,
}

/// Accepted input shape:
/// - JSON array of row objects: [{"col":1,...}, ...]
/// - or object: {"query":"...", "rows":[...]} (query stored in manifest notes)
fn validate_schema(schema: &SqlSchema, limits: &crate::adapters::types::InputLimits) -> Result<(), AdapterError> {
    if schema.fields.is_empty() { return Err(AdapterError::Schema("schema.fields must not be empty".into())); }
    if schema.fields.len() > limits.max_fields { return Err(AdapterError::Limit("too many schema fields".into())); }
    let mut seen = std::collections::BTreeSet::new();
    for f in &schema.fields {
        if f.name.is_empty() { return Err(AdapterError::Schema("field name must not be empty".into())); }
        if !seen.insert(f.name.clone()) { return Err(AdapterError::Schema(format!("duplicate field name '{}'", f.name))); }
        if let Some(max)=f.max_bytes { if max > limits.max_field_bytes { return Err(AdapterError::Limit(format!("schema max_bytes for '{}' exceeds limit {}", f.name, limits.max_field_bytes))); } }
    }
    Ok(())
}
fn validate_mapping(schema: &SqlSchema, mapping: &SqlMapping, ctx: &LowerCtx) -> Result<(), AdapterError> {
    crate::adapters::types::validate_mode(mapping.mode, ctx.mode)?;
    let names: std::collections::BTreeSet<_> = schema.fields.iter().map(|f| f.name.clone()).collect();
    let check_list = |list: &[String], label: &str| -> Result<(), AdapterError> {
        let mut seen = std::collections::BTreeSet::new();
        for n in list { if !names.contains(n) { return Err(AdapterError::Mapping(format!("{label} references unknown field '{n}'"))); } if !seen.insert(n.clone()) { return Err(AdapterError::Mapping(format!("{label} contains duplicate field '{n}'"))); } }
        Ok(())
    };
    check_list(&mapping.load_fields, "load_fields")?;
    check_list(&mapping.pack_fields, "pack_fields")?;
    for c in &mapping.comparisons { if !names.contains(&c.field) { return Err(AdapterError::Mapping(format!("comparison references unknown field '{}'", c.field))); } match c.op.to_ascii_lowercase().as_str() { "cmp_eq"|"cmpeq" => {}, other => return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'"))) } }
    match mapping.pack_as.as_str() { "bytes_le_words"|"u32_le_words" => {}, other => return Err(AdapterError::Mapping(format!("unsupported pack_as '{other}' (expected bytes_le_words|u32_le_words)"))) }
    if ctx.mode == AdapterMode::CircuitInput && mapping.input_layout.is_none() && ctx.input_layout.is_none() { return Err(AdapterError::Mapping("circuit-input mode requires input_layout".into())); }
    Ok(())
}

pub fn lower_sql_result_set<R: Read>(mut r: R, schema: SqlSchema, mapping: SqlMapping, ctx: &LowerCtx) -> Result<AdapterOutput, AdapterError> {
    let mut raw = Vec::new();
    r.read_to_end(&mut raw)?;
    if raw.len() > ctx.limits.max_input_bytes {
        return Err(AdapterError::Limit(format!("input {} bytes exceeds max_input_bytes {}", raw.len(), ctx.limits.max_input_bytes)));
    }
    let input_commitment_hex = sha256_hex(&raw);
    validate_schema(&schema, &ctx.limits)?;
    validate_mapping(&schema, &mapping, ctx)?;

    let v: serde_json::Value = serde_json::from_slice(&raw)?;
    let (query, rows_val) = match &v {
        serde_json::Value::Array(_) => (None, &v),
        serde_json::Value::Object(m) => {
            let q = m.get("query").and_then(|x| x.as_str()).map(|s| s.to_string());
            let rows = m.get("rows").ok_or_else(|| AdapterError::InvalidInput("sql result-set object must contain 'rows' array".into()))?;
            (q, rows)
        }
        _ => return Err(AdapterError::InvalidInput("sql result-set input must be a JSON array or object with 'rows'".into())),
    };
    let arr = rows_val.as_array().ok_or_else(|| AdapterError::InvalidInput("'rows' must be a JSON array".into()))?;
    if (arr.len() as u64) > ctx.limits.max_records { return Err(AdapterError::Limit("too many records".into())); }

    let mut rows: Vec<Vec<String>> = Vec::new();
    for row_v in arr {
        let obj = row_v.as_object().ok_or_else(|| AdapterError::InvalidInput("each row must be a JSON object".into()))?;
        let mut row = Vec::with_capacity(schema.fields.len());
        for f in &schema.fields {
            let cell_v = obj.get(&f.name).ok_or_else(|| AdapterError::InvalidInput(format!("row missing field '{}'", f.name)))?;
            let cell = json_to_cell(cell_v, f, &schema.null_policy)?;
            validate_cell(&cell, f, &schema.null_policy, ctx.limits.max_field_bytes)?;
            row.push(cell);
        }
        rows.push(row);
    }
    if let RecordOrder::ByKey(ref key) = schema.record_order { stable_sort_by_key(&mut rows, &schema, key)?; }

    let schema_hash_hex = schema_hash(&schema, &mapping)?;
    let mut p = Program::new();
    let mut wires = WireAllocator::default();
    match ctx.mode {
        AdapterMode::CircuitInput => lower_circuit_input(&schema, &mapping, &rows, &mut p, &mut wires, ctx)?,
        AdapterMode::Semantic => lower_semantic(&schema, &mapping, &rows, &mut p, &mut wires, ctx)?,
    }

    let mut source = BTreeMap::new();
    source.insert("format".into(), "sql-result-set".into());
    if let Some(ref q) = query { source.insert("query".into(), q.clone()); }
    let record_order_note = match &schema.record_order { RecordOrder::AsIs => "as-is".to_string(), RecordOrder::ByKey(k) => format!("by-key:{k}") };
    let null_policy_note = match schema.null_policy { NullPolicy::Error => "error", NullPolicy::Zero => "zero" };
    let mut notes = vec![
        format!("record_order={record_order_note}"),
        format!("null_policy={null_policy_note}"),
        "scope=v1 result-set snapshot (no SQL execution)".into(),
        "normalization=numbers=plain_decimal;json_scalars_only;no_sql_execution".into(),
        "streaming=buffered_with_limits (input fully read; rows buffered; limits enforced)".into(),
    ];
    if ctx.mode == AdapterMode::Semantic { notes.push("semantic_mode=experimental (IR v1 lacks explicit lhs/rhs compare operands; circuit-input is runtime-contract path)".into()); }
    if let Some(q) = query { notes.push(format!("query_pinned={q}")); }

    let manifest = AdapterManifest {
        adapter: "sql".into(),
        adapter_version: 1,
        mode: ctx.mode,
        source,
        schema_hash_hex,
        input_commitment_hex,
        record_count: rows.len() as u64,
        field_order: schema.fields.iter().map(|f| f.name.clone()).collect(),
        domain_policy: mapping.domain_policy.clone().or(ctx.domain_policy.clone()),
        input_layout: mapping.input_layout.clone().or(ctx.input_layout.clone()),
        notes,
    };
    Ok(AdapterOutput { program: p, manifest })
}

fn json_to_cell(v: &serde_json::Value, f: &SqlField, null_policy: &NullPolicy) -> Result<String, AdapterError> {
    if v.is_null() {
        if f.nullable {
            return match null_policy { NullPolicy::Error => Err(AdapterError::InvalidInput(format!("null for field '{}' but null_policy=error", f.name))), NullPolicy::Zero => Ok(String::new()) };
        }
        return Err(AdapterError::InvalidInput(format!("null for non-nullable field '{}'", f.name)));
    }
    Ok(match v {
        serde_json::Value::Bool(b) => if *b { "true".into() } else { "false".into() },
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => s.clone(),
        _ => return Err(AdapterError::InvalidInput(format!("field '{}' must be scalar (bool/number/string)", f.name))),
    })
}

fn lower_circuit_input(schema: &SqlSchema, mapping: &SqlMapping, rows: &[Vec<String>], p: &mut Program, wires: &mut WireAllocator, ctx: &LowerCtx) -> Result<(), AdapterError> {
    let layout = mapping.input_layout.as_ref().or(ctx.input_layout.as_ref())
        .ok_or_else(|| AdapterError::Mapping("circuit-input mode requires input_layout".into()))?;
    let pack_fields: Vec<String> = if mapping.pack_fields.is_empty() { schema.fields.iter().map(|f| f.name.clone()).collect() } else { mapping.pack_fields.clone() };
    let mut words: Vec<u16> = Vec::new();
    for row in rows {
        for name in &pack_fields {
            let (f, cell) = field_and_cell(schema, row, name)?;
            encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?;
        }
    }
    let total_bits = (words.len() as u64) * 16;
    if total_bits > layout.n1 as u64 {
        return Err(AdapterError::Layout(format!("input uses {} bits but layout.n1 allows {} bits", total_bits, layout.n1)));
    }
    for (i, wval) in words.iter().enumerate() {
        let dst = i as u16;
        let _ = wires.alloc();
        p.push(Instr::new(Op::Load, Domain::Gc, ctx.batch_id, dst, *wval));
    }
    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn lower_semantic(schema: &SqlSchema, mapping: &SqlMapping, rows: &[Vec<String>], p: &mut Program, wires: &mut WireAllocator, ctx: &LowerCtx) -> Result<(), AdapterError> {
    let policy = mapping.domain_policy.clone().or(ctx.domain_policy.clone()).unwrap_or_default();
    let load_fields: Vec<String> = if mapping.load_fields.is_empty() { schema.fields.iter().map(|f| f.name.clone()).collect() } else { mapping.load_fields.clone() };
    for (ridx, row) in rows.iter().enumerate() {
        let batch = ctx.batch_id.saturating_add(ridx as u16);
        let mut field_wire: BTreeMap<String, u16> = BTreeMap::new();
        for name in &load_fields {
            let (f, cell) = field_and_cell(schema, row, name)?;
            let domain = policy.domain_for(name);
            let mut words = Vec::new();
            encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?;
            if words.is_empty() { words.push(0); }
            let base = wires.alloc();
            field_wire.insert(name.clone(), base);
            for (k, wval) in words.iter().enumerate() {
                let dst = if k == 0 { base } else { wires.alloc() };
                p.push(Instr::new(Op::Load, domain, batch, dst, *wval));
                if k != 0 { wires.release(dst); }
            }
        }
        for cmp in &mapping.comparisons {
            let (f, _cell) = field_and_cell(schema, row, &cmp.field)?;
            let _lhs_wire = *field_wire.get(&cmp.field).ok_or_else(|| AdapterError::Mapping(format!("comparison references unloaded field '{}'", cmp.field)))?;
            let rhs = encode_compare_const(cmp, f)?;
            let dst = wires.alloc();
            match cmp.op.to_ascii_lowercase().as_str() {
                "cmp_eq" | "cmpeq" => { p.push(Instr::new(Op::CmpEq, Domain::Gc, batch, dst, rhs)); }
                other => return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'"))),
            }
            wires.release(dst);
        }
        for (_, w) in field_wire { wires.release(w); }
    }
    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn field_and_cell<'a>(schema: &'a SqlSchema, row: &'a [String], name: &str) -> Result<(&'a SqlField, &'a str), AdapterError> {
    let pos = schema.fields.iter().position(|f| f.name == name).ok_or_else(|| AdapterError::Mapping(format!("unknown field '{name}'")))?;
    let cell = row.get(pos).ok_or_else(|| AdapterError::InvalidInput(format!("row missing field '{name}'")))?;
    Ok((&schema.fields[pos], cell.as_str()))
}

fn validate_cell(cell: &str, f: &SqlField, null_policy: &NullPolicy, max_field_bytes: usize) -> Result<(), AdapterError> {
    if cell.is_empty() {
        if f.nullable {
            return match null_policy { NullPolicy::Error => Err(AdapterError::InvalidInput(format!("null value for field '{}' but null_policy=error", f.name))), NullPolicy::Zero => Ok(()) };
        }
        if matches!(f.r#type, SqlType::Utf8 | SqlType::Bytes) { /* empty is a value */ } else {
            return Err(AdapterError::InvalidInput(format!("empty value for non-nullable field '{}'", f.name)));
        }
    }
    if cell.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' exceeds max_field_bytes", f.name))); }
    if let Some(max) = f.max_bytes {
        let byte_len = match f.r#type { SqlType::Utf8 => cell.as_bytes().len(), SqlType::Bytes => decode_bytes_len(cell)?, _ => cell.as_bytes().len() };
        if byte_len > max { return Err(AdapterError::Limit(format!("field '{}' exceeds schema max_bytes {}", f.name, max))); }
    }
    Ok(())
}
fn decode_bytes_len(cell: &str) -> Result<usize, AdapterError> {
    if let Some(hex) = cell.strip_prefix("0x").or_else(|| cell.strip_prefix("0X")) {
        if hex.len() % 2 != 0 { return Err(AdapterError::InvalidInput("hex bytes must have even length".into())); }
        Ok(hex.len() / 2)
    } else { Ok(cell.as_bytes().len()) }
}
fn stable_sort_by_key(rows: &mut [Vec<String>], schema: &SqlSchema, key: &str) -> Result<(), AdapterError> {
    let pos = schema.fields.iter().position(|f| f.name == key).ok_or_else(|| AdapterError::Schema(format!("record_order by-key references unknown field '{key}'")))?;
    rows.sort_by(|a, b| a.get(pos).cmp(&b.get(pos)));
    Ok(())
}
fn encode_field_to_words(cell: &str, f: &SqlField, out: &mut Vec<u16>, max_field_bytes: usize) -> Result<(), AdapterError> {
    if cell.is_empty() && f.nullable { out.push(0); return Ok(()); }
    match f.r#type {
        SqlType::Bool => out.push(parse_bool(cell)? as u16),
        SqlType::U8 => out.push(parse_u64(cell, u8::MAX as u64)? as u16),
        SqlType::U16 => out.push(parse_u64(cell, u16::MAX as u64)? as u16),
        SqlType::U32 => { let v = parse_u64(cell, u32::MAX as u64)? as u32; out.push((v & 0xFFFF) as u16); out.push(((v >> 16) & 0xFFFF) as u16); }
        SqlType::U64 => { let v = parse_u64_full(cell)?; for k in 0..4 { out.push(((v >> (16 * k)) & 0xFFFF) as u16); } }
        SqlType::I16 => { let v = parse_i64(cell, i16::MIN as i64, i16::MAX as i64)? as i16 as u16; out.push(v); }
        SqlType::I32 => { let v = parse_i64(cell, i32::MIN as i64, i32::MAX as i64)? as i32 as u32; out.push((v & 0xFFFF) as u16); out.push(((v >> 16) & 0xFFFF) as u16); }
        SqlType::I64 => { let v: i64 = cell.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid i64 for '{}'", f.name)))?; let uv = v as u64; for k in 0..4 { out.push(((uv >> (16 * k)) & 0xFFFF) as u16); } }
        SqlType::Bytes => { let bytes = parse_bytes(cell)?; if bytes.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); } push_bytes_le_words(&bytes, out); }
        SqlType::Utf8 => { let bytes = cell.as_bytes(); if bytes.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); } push_bytes_le_words(bytes, out); }
    }
    Ok(())
}
fn push_bytes_le_words(bytes: &[u8], out: &mut Vec<u16>) {
    if bytes.is_empty() { out.push(0); return; }
    for ch in bytes.chunks(2) { let mut b=[0u8;2]; b[..ch.len()].copy_from_slice(ch); out.push(u16::from_le_bytes(b)); }
}
fn parse_bool(cell: &str) -> Result<bool, AdapterError> { match cell.trim().to_ascii_lowercase().as_str() { "true"|"1"|"yes"=>Ok(true), "false"|"0"|"no"=>Ok(false), _=>Err(AdapterError::InvalidInput(format!("invalid bool '{cell}'"))) } }
fn ensure_plain_decimal(s: &str, signed: bool) -> Result<(), AdapterError> {
    let bytes=s.as_bytes(); if bytes.is_empty(){ return Err(AdapterError::InvalidInput("empty numeric value".into())); }
    let start = if signed && bytes[0]==b'-' {1} else {0};
    if start==bytes.len() || bytes[start..].iter().any(|b| !b.is_ascii_digit()) { return Err(AdapterError::InvalidInput(format!("non-canonical numeric value '{s}' (expected plain decimal digits)"))); }
    Ok(())
}
fn parse_u64(cell: &str, max: u64) -> Result<u64, AdapterError> { let s=cell.trim(); ensure_plain_decimal(s,false)?; let v: u64 = s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid unsigned int '{cell}'")))?; if v>max { return Err(AdapterError::InvalidInput(format!("value {v} out of range (max {max})"))); } Ok(v) }
fn parse_u64_full(cell: &str) -> Result<u64, AdapterError> { let s=cell.trim(); ensure_plain_decimal(s,false)?; s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid u64 '{cell}'"))) }
fn parse_i64(cell: &str, min: i64, max: i64) -> Result<i64, AdapterError> { let s=cell.trim(); ensure_plain_decimal(s,true)?; let v: i64 = s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid signed int '{cell}'")))?; if v<min||v>max { return Err(AdapterError::InvalidInput(format!("value {v} out of range ({min}..{max})"))); } Ok(v) }
fn parse_bytes(cell: &str) -> Result<Vec<u8>, AdapterError> {
    if let Some(hex) = cell.strip_prefix("0x").or_else(|| cell.strip_prefix("0X")) {
        if hex.len() % 2 != 0 { return Err(AdapterError::InvalidInput("hex bytes must have even length".into())); }
        let mut out = Vec::with_capacity(hex.len()/2); let bytes = hex.as_bytes(); let mut i=0; while i<bytes.len() { out.push((decode_nibble(bytes[i])?<<4)|decode_nibble(bytes[i+1])?); i+=2; } Ok(out)
    } else { Ok(cell.as_bytes().to_vec()) }
}
fn decode_nibble(b: u8) -> Result<u8, AdapterError> { match b { b'0'..=b'9'=>Ok(b-b'0'), b'a'..=b'f'=>Ok(b-b'a'+10), b'A'..=b'F'=>Ok(b-b'A'+10), _=>Err(AdapterError::InvalidInput("invalid hex digit".into())) } }
fn encode_compare_const(cmp: &SqlCompare, f: &SqlField) -> Result<u16, AdapterError> {
    if let Some(b)=cmp.const_bool { return Ok(b as u16); }
    if let Some(v)=cmp.const_u64 { if v>u16::MAX as u64 { return Err(AdapterError::Mapping("const_u64 too large for v1 immediate compare (max u16)".into())); } return Ok(v as u16); }
    if let Some(s)=&cmp.const_utf8 { let mut words=Vec::new(); push_bytes_le_words(s.as_bytes(), &mut words); if words.len()!=1 { return Err(AdapterError::Mapping(format!("const_utf8 for field '{}' must encode to exactly 1 LE word in v1 (got {} words)", f.name, words.len()))); } return Ok(words[0]); }
    Err(AdapterError::Mapping(format!("comparison for field '{}' missing constant", cmp.field)))
}
fn sha256_hex(bytes: &[u8]) -> String { let mut h=Sha256::new(); h.update(bytes); hex_encode(&h.finalize()) }
fn schema_hash(schema: &SqlSchema, mapping: &SqlMapping) -> Result<String, AdapterError> {
    #[derive(serde::Serialize)]
    struct Canonical<'a> { schema: &'a SqlSchema, mapping: &'a SqlMapping }
    Ok(sha256_hex(&serde_json::to_vec(&Canonical { schema, mapping })?))
}
