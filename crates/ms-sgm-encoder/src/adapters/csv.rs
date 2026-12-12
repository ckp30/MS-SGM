use crate::adapters::mapping::{DomainPolicy, InputLayout};
use crate::adapters::types::{
    hex_encode, AdapterError, AdapterManifest, AdapterMode, AdapterOutput, LowerCtx,
};
use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Debug, Clone, Deserialize)]
pub struct CsvSchema {
    #[serde(default = "default_true")]
    pub has_header: bool,
    #[serde(default = "default_comma")]
    pub delimiter: String,
    #[serde(default)]
    pub record_order: RecordOrder,
    #[serde(default = "default_null_policy")]
    pub null_policy: NullPolicy,
    pub fields: Vec<CsvField>,
}

fn default_true() -> bool { true }
fn default_comma() -> String { ",".into() }
fn default_null_policy() -> NullPolicy { NullPolicy::Error }

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum RecordOrder {
    #[default]
    AsIs,
    ByKey(String),
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NullPolicy {
    Error,
    Zero,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CsvField {
    pub name: String,
    pub r#type: CsvType,
    #[serde(default)]
    pub nullable: bool,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CsvType {
    Bool,
    U8,
    U16,
    U32,
    U64,
    I16,
    I32,
    I64,
    Bytes,
    Utf8,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CsvMapping {
    pub mode: AdapterMode,
    #[serde(default)]
    pub domain_policy: Option<DomainPolicy>,
    pub input_layout: Option<InputLayout>,
    #[serde(default)]
    pub load_fields: Vec<String>,
    #[serde(default)]
    pub comparisons: Vec<CsvCompare>,
    #[serde(default)]
    pub pack_fields: Vec<String>,
    #[serde(default = "default_pack_as")]
    pub pack_as: String,
}

fn default_pack_as() -> String { "bytes_le_words".into() }

#[derive(Debug, Clone, Deserialize)]
pub struct CsvCompare {
    pub op: String,
    pub field: String,
    pub const_u64: Option<u64>,
    pub const_utf8: Option<String>,
    pub const_bool: Option<bool>,
}

fn validate_schema(schema: &CsvSchema, limits: &crate::adapters::types::InputLimits) -> Result<(), AdapterError> {
    if schema.fields.is_empty() {
        return Err(AdapterError::Schema("schema.fields must not be empty".into()));
    }
    if schema.fields.len() > limits.max_fields {
        return Err(AdapterError::Limit("too many schema fields".into()));
    }
    let mut seen = std::collections::BTreeSet::new();
    for f in &schema.fields {
        if f.name.is_empty() { return Err(AdapterError::Schema("field name must not be empty".into())); }
        if !seen.insert(f.name.clone()) {
            return Err(AdapterError::Schema(format!("duplicate field name '{}'", f.name)));
        }
        if let Some(max) = f.max_bytes {
            if max > limits.max_field_bytes {
                return Err(AdapterError::Limit(format!("schema max_bytes for '{}' exceeds limit {}", f.name, limits.max_field_bytes)));
            }
        }
    }
    Ok(())
}

fn validate_mapping(schema: &CsvSchema, mapping: &CsvMapping, ctx: &LowerCtx) -> Result<(), AdapterError> {
    crate::adapters::types::validate_mode(mapping.mode, ctx.mode)?;
    let names: std::collections::BTreeSet<_> = schema.fields.iter().map(|f| f.name.clone()).collect();
    let check_list = |list: &[String], label: &str| -> Result<(), AdapterError> {
        let mut seen = std::collections::BTreeSet::new();
        for n in list {
            if !names.contains(n) { return Err(AdapterError::Mapping(format!("{label} references unknown field '{n}'"))); }
            if !seen.insert(n.clone()) { return Err(AdapterError::Mapping(format!("{label} contains duplicate field '{n}'"))); }
        }
        Ok(())
    };
    check_list(&mapping.load_fields, "load_fields")?;
    check_list(&mapping.pack_fields, "pack_fields")?;
    for c in &mapping.comparisons {
        if !names.contains(&c.field) { return Err(AdapterError::Mapping(format!("comparison references unknown field '{}'", c.field))); }
        match c.op.to_ascii_lowercase().as_str() {
            "cmp_eq" | "cmpeq" => {}
            other => return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'"))),
        }
    }
    match mapping.pack_as.as_str() {
        "bytes_le_words" | "u32_le_words" => {}
        other => return Err(AdapterError::Mapping(format!("unsupported pack_as '{other}' (expected bytes_le_words|u32_le_words)"))),
    }
    match ctx.mode {
        AdapterMode::CircuitInput => {
            if mapping.input_layout.is_none() && ctx.input_layout.is_none() {
                return Err(AdapterError::Mapping("circuit-input mode requires input_layout".into()));
            }
        }
        AdapterMode::Semantic => {
            // experimental: allowed but explicitly marked in manifest
        }
    }
    Ok(())
}

pub fn lower_csv<R: Read>(
    mut r: R,
    schema: CsvSchema,
    mapping: CsvMapping,
    ctx: &LowerCtx,
) -> Result<AdapterOutput, AdapterError> {
    // 0) Read raw input (for commitment) with size limit.
    let mut raw = Vec::new();
    r.read_to_end(&mut raw)?;
    if raw.len() > ctx.limits.max_input_bytes {
        return Err(AdapterError::Limit(format!(
            "input {} bytes exceeds max_input_bytes {}",
            raw.len(),
            ctx.limits.max_input_bytes
        )));
    }
    let input_commitment_hex = sha256_hex(&raw);

    validate_schema(&schema, &ctx.limits)?;
    validate_mapping(&schema, &mapping, ctx)?;

    // 1) Parse CSV.
    let delim = parse_delim(&schema.delimiter)?;
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(schema.has_header)
        .delimiter(delim)
        .flexible(false)
        .from_reader(raw.as_slice());

    // 2) Resolve header -> schema field indices.
    let headers: Vec<String> = if schema.has_header {
        rdr.headers()
            .map_err(|e| AdapterError::Csv(e.to_string()))?
            .iter()
            .map(|s| s.to_string())
            .collect()
    } else {
        (0..schema.fields.len()).map(|i| format!("col{i}")).collect()
    };
    let col_index = resolve_columns(&headers, &schema)?;

    // 3) Read & validate records.
    let mut rows: Vec<Vec<String>> = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| AdapterError::Csv(e.to_string()))?;
        if (rows.len() as u64) >= ctx.limits.max_records {
            return Err(AdapterError::Limit("too many records".into()));
        }
        let mut row = Vec::with_capacity(schema.fields.len());
        for f in &schema.fields {
            let idx = *col_index.get(&f.name).ok_or_else(|| {
                AdapterError::Schema(format!("missing column index for field '{}'", f.name))
            })?;
            let cell = rec.get(idx).unwrap_or("");
            validate_cell(cell, f, &schema.null_policy, ctx.limits.max_field_bytes)?;
            row.push(cell.to_string());
        }
        rows.push(row);
    }
    if let RecordOrder::ByKey(ref key) = schema.record_order {
        stable_sort_by_key(&mut rows, &schema, key)?;
    }

    // 4) Lower.
    let schema_hash_hex = schema_hash(&schema, &mapping)?;
    let mut p = Program::new();
    let mut wires = WireAllocator::default();

    match ctx.mode {
        AdapterMode::CircuitInput => lower_circuit_input(&schema, &mapping, &rows, &mut p, &mut wires, ctx)?,
        AdapterMode::Semantic => lower_semantic(&schema, &mapping, &rows, &mut p, &mut wires, ctx)?,
    }

    // 5) Manifest.
    let mut source = BTreeMap::new();
    source.insert("format".into(), "csv".into());
    let record_order_note = match &schema.record_order {
        RecordOrder::AsIs => "as-is".to_string(),
        RecordOrder::ByKey(k) => format!("by-key:{k}"),
    };
    let null_policy_note = match schema.null_policy {
        NullPolicy::Error => "error",
        NullPolicy::Zero => "zero",
    };
    let mut notes = vec![
        format!("record_order={record_order_note}"),
        format!("null_policy={null_policy_note}"),
        format!("pack_as={}", mapping.pack_as),
        "normalization=nfc:none;numbers=plain_decimal;bytes=0xhex_or_utf8".into(),
        "streaming=buffered_with_limits (input fully read; rows buffered; limits enforced)".into(),
    ];
    if ctx.mode == AdapterMode::Semantic {
        notes.push("semantic_mode=experimental (IR v1 lacks explicit lhs/rhs compare operands; circuit-input is runtime-contract path)".into());
    }
    let manifest = AdapterManifest {
        adapter: "csv".into(),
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

fn lower_circuit_input(
    schema: &CsvSchema,
    mapping: &CsvMapping,
    rows: &[Vec<String>],
    p: &mut Program,
    wires: &mut WireAllocator,
    ctx: &LowerCtx,
) -> Result<(), AdapterError> {
    let layout = mapping
        .input_layout
        .as_ref()
        .or(ctx.input_layout.as_ref())
        .ok_or_else(|| AdapterError::Mapping("circuit-input mode requires input_layout".into()))?;

    let pack_fields: Vec<String> = if mapping.pack_fields.is_empty() {
        schema.fields.iter().map(|f| f.name.clone()).collect()
    } else {
        mapping.pack_fields.clone()
    };

    let mut words: Vec<u16> = Vec::new();
    for row in rows {
        for name in &pack_fields {
            let (f, cell) = field_and_cell(schema, row, name)?;
            encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?;
        }
    }

    let total_bits = (words.len() as u64) * 16;
    if total_bits > layout.n1 as u64 {
        return Err(AdapterError::Layout(format!(
            "input uses {} bits but layout.n1 allows {} bits",
            total_bits, layout.n1
        )));
    }

    // Emit LOADs in canonical order. dst_wire is sequential slot index (matches mem_guard).
    for (i, wval) in words.iter().enumerate() {
        let dst = i as u16; // deterministic, matches runtime load_arg0_words_le_to_party_input_bits
        let _ = wires.alloc(); // keep allocator in sync (not strictly needed here)
        p.push(Instr::new(Op::Load, Domain::Gc, ctx.batch_id, dst, *wval));
    }
    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn lower_semantic(
    schema: &CsvSchema,
    mapping: &CsvMapping,
    rows: &[Vec<String>],
    p: &mut Program,
    wires: &mut WireAllocator,
    ctx: &LowerCtx,
) -> Result<(), AdapterError> {
    let policy = mapping
        .domain_policy
        .clone()
        .or(ctx.domain_policy.clone())
        .unwrap_or_default();

    let load_fields: Vec<String> = if mapping.load_fields.is_empty() {
        schema.fields.iter().map(|f| f.name.clone()).collect()
    } else {
        mapping.load_fields.clone()
    };

    for (ridx, row) in rows.iter().enumerate() {
        let batch = ctx.batch_id.saturating_add(ridx as u16);
        let mut field_wire: BTreeMap<String, u16> = BTreeMap::new();
        let mut field_first_word: BTreeMap<String, u16> = BTreeMap::new();

        for name in &load_fields {
            let (f, cell) = field_and_cell(schema, row, name)?;
            let domain = policy.domain_for(name);
            let mut words = Vec::new();
            encode_field_to_words(cell, f, &mut words, ctx.limits.max_field_bytes)?;
            if words.is_empty() {
                words.push(0);
            }
            let base = wires.alloc();
            field_wire.insert(name.clone(), base);
            field_first_word.insert(name.clone(), words[0]);
            for (k, wval) in words.iter().enumerate() {
                let dst = if k == 0 { base } else { wires.alloc() };
                p.push(Instr::new(Op::Load, domain, batch, dst, *wval));
                if k != 0 {
                    wires.release(dst); // compact: extra words not retained as named wires (v1)
                }
            }
        }

        // Declarative comparisons (GC). v1: compare against constant immediate word.
        for cmp in &mapping.comparisons {
            let (f, _cell) = field_and_cell(schema, row, &cmp.field)?;
            let _lhs_wire = *field_wire.get(&cmp.field).ok_or_else(|| {
                AdapterError::Mapping(format!("comparison references unloaded field '{}'", cmp.field))
            })?;
            let rhs = encode_compare_const(cmp, f)?;
            let dst = wires.alloc();
            match cmp.op.to_ascii_lowercase().as_str() {
                "cmp_eq" | "cmpeq" => {
                    p.push(Instr::new(Op::CmpEq, Domain::Gc, batch, dst, rhs));
                }
                other => {
                    return Err(AdapterError::Mapping(format!("unsupported comparison op '{other}'")));
                }
            }
            // NOTE (v1 IR): CmpEq encodes (dst, arg0=rhs immediate). The lhs binding is recorded
            // in manifest/mapping semantics; when IR gains explicit lhs operand, this lowers to
            // a 2-operand compare without changing the adapter contract.
            let _ = field_first_word.get(&cmp.field);
            wires.release(dst);
        }

        for (_, w) in field_wire {
            wires.release(w);
        }
    }

    p.push(Instr::new(Op::RevealMac, Domain::Gc, ctx.batch_id, 0, 0));
    Ok(())
}

fn field_and_cell<'a>(
    schema: &'a CsvSchema,
    row: &'a [String],
    name: &str,
) -> Result<(&'a CsvField, &'a str), AdapterError> {
    let pos = schema
        .fields
        .iter()
        .position(|f| f.name == name)
        .ok_or_else(|| AdapterError::Mapping(format!("unknown field '{name}'")))?;
    let cell = row
        .get(pos)
        .ok_or_else(|| AdapterError::InvalidInput(format!("row missing field '{name}'")))?;
    Ok((&schema.fields[pos], cell.as_str()))
}

fn parse_delim(s: &str) -> Result<u8, AdapterError> {
    let bytes = s.as_bytes();
    if bytes.len() == 1 {
        return Ok(bytes[0]);
    }
    match s {
        "\\t" | "tab" => Ok(b'\t'),
        _ => Err(AdapterError::Schema(format!("delimiter must be a single byte, got '{s}'"))),
    }
}

fn resolve_columns(headers: &[String], schema: &CsvSchema) -> Result<BTreeMap<String, usize>, AdapterError> {
    let mut map: BTreeMap<String, usize> = BTreeMap::new();
    for (i, h) in headers.iter().enumerate() {
        if map.insert(h.clone(), i).is_some() {
            return Err(AdapterError::Schema(format!("duplicate CSV header '{h}'")));
        }
    }
    // Ensure all schema fields exist. Extra columns are allowed but ignored (canonical = schema.fields).
    for f in &schema.fields {
        if !map.contains_key(&f.name) {
            return Err(AdapterError::Schema(format!("CSV missing required column '{}'", f.name)));
        }
    }
    Ok(map)
}

fn validate_cell(cell: &str, f: &CsvField, null_policy: &NullPolicy, max_field_bytes: usize) -> Result<(), AdapterError> {
    if cell.is_empty() {
        if f.nullable {
            return match null_policy {
                NullPolicy::Error => Err(AdapterError::InvalidInput(format!("null value for field '{}' but null_policy=error", f.name))),
                NullPolicy::Zero => Ok(()),
            };
        }
        // empty non-nullable: allow only for utf8/bytes if explicitly desired? no, be strict.
        if matches!(f.r#type, CsvType::Utf8 | CsvType::Bytes) {
            // empty string/bytes is a value, allowed.
        } else {
            return Err(AdapterError::InvalidInput(format!("empty value for non-nullable field '{}'", f.name)));
        }
    }
    if cell.len() > max_field_bytes {
        return Err(AdapterError::Limit(format!("field '{}' exceeds max_field_bytes", f.name)));
    }
    if let Some(max) = f.max_bytes {
        let byte_len = match f.r#type {
            CsvType::Utf8 => cell.as_bytes().len(),
            CsvType::Bytes => decode_bytes_len(cell)?,
            _ => cell.as_bytes().len(),
        };
        if byte_len > max {
            return Err(AdapterError::Limit(format!("field '{}' exceeds schema max_bytes {}", f.name, max)));
        }
    }
    Ok(())
}

fn decode_bytes_len(cell: &str) -> Result<usize, AdapterError> {
    // Accept hex (0x... or pure hex) or plain utf8 bytes length marker? keep simple: hex with 0x prefix.
    if let Some(hex) = cell.strip_prefix("0x").or_else(|| cell.strip_prefix("0X")) {
        if hex.len() % 2 != 0 { return Err(AdapterError::InvalidInput("hex bytes must have even length".into())); }
        Ok(hex.len() / 2)
    } else {
        Ok(cell.as_bytes().len())
    }
}

fn stable_sort_by_key(rows: &mut [Vec<String>], schema: &CsvSchema, key: &str) -> Result<(), AdapterError> {
    let pos = schema.fields.iter().position(|f| f.name == key)
        .ok_or_else(|| AdapterError::Schema(format!("record_order by-key references unknown field '{key}'")))?;
    rows.sort_by(|a, b| a.get(pos).cmp(&b.get(pos))); // stable sort
    Ok(())
}

fn encode_field_to_words(
    cell: &str,
    f: &CsvField,
    out: &mut Vec<u16>,
    max_field_bytes: usize,
) -> Result<(), AdapterError> {
    if cell.is_empty() && f.nullable {
        // NullPolicy::Zero normalized as zero value.
        out.push(0);
        return Ok(());
    }
    match f.r#type {
        CsvType::Bool => out.push(parse_bool(cell)? as u16),
        CsvType::U8 => out.push(parse_u64(cell, u8::MAX as u64)? as u16),
        CsvType::U16 => out.push(parse_u64(cell, u16::MAX as u64)? as u16),
        CsvType::U32 => {
            let v = parse_u64(cell, u32::MAX as u64)? as u32;
            out.push((v & 0xFFFF) as u16);
            out.push(((v >> 16) & 0xFFFF) as u16);
        }
        CsvType::U64 => {
            let v = parse_u64_full(cell)?;
            for k in 0..4 { out.push(((v >> (16 * k)) & 0xFFFF) as u16); }
        }
        CsvType::I16 => {
            let v = parse_i64(cell, i16::MIN as i64, i16::MAX as i64)? as i16 as u16;
            out.push(v);
        }
        CsvType::I32 => {
            let v = parse_i64(cell, i32::MIN as i64, i32::MAX as i64)? as i32 as u32;
            out.push((v & 0xFFFF) as u16);
            out.push(((v >> 16) & 0xFFFF) as u16);
        }
        CsvType::I64 => {
            let v: i64 = cell.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid i64 for '{}'", f.name)))?;
            let uv = v as u64;
            for k in 0..4 { out.push(((uv >> (16 * k)) & 0xFFFF) as u16); }
        }
        CsvType::Bytes => {
            let bytes = parse_bytes(cell)?;
            if bytes.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); }
            push_bytes_le_words(&bytes, out);
        }
        CsvType::Utf8 => {
            let bytes = cell.as_bytes();
            if bytes.len() > max_field_bytes { return Err(AdapterError::Limit(format!("field '{}' too large", f.name))); }
            push_bytes_le_words(bytes, out);
        }
    }
    Ok(())
}

fn push_bytes_le_words(bytes: &[u8], out: &mut Vec<u16>) {
    if bytes.is_empty() {
        out.push(0);
        return;
    }
    for ch in bytes.chunks(2) {
        let mut b = [0u8; 2];
        b[..ch.len()].copy_from_slice(ch);
        out.push(u16::from_le_bytes(b));
    }
}

fn parse_bool(cell: &str) -> Result<bool, AdapterError> {
    match cell.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(AdapterError::InvalidInput(format!("invalid bool '{cell}'"))),
    }
}

fn ensure_plain_decimal(s: &str, signed: bool) -> Result<(), AdapterError> {
    let bytes = s.as_bytes();
    if bytes.is_empty() { return Err(AdapterError::InvalidInput("empty numeric value".into())); }
    let start = if signed && bytes[0] == b'-' { 1 } else { 0 };
    if start == bytes.len() { return Err(AdapterError::InvalidInput(format!("invalid numeric value '{s}'"))); }
    if bytes[start..].iter().any(|b| !b.is_ascii_digit()) {
        return Err(AdapterError::InvalidInput(format!("non-canonical numeric value '{s}' (expected plain decimal digits)")));
    }
    Ok(())
}
fn parse_u64(cell: &str, max: u64) -> Result<u64, AdapterError> {
    let s = cell.trim();
    ensure_plain_decimal(s, false)?;
    let v: u64 = s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid unsigned int '{cell}'")))?;
    if v > max { return Err(AdapterError::InvalidInput(format!("value {v} out of range (max {max})"))); }
    Ok(v)
}
fn parse_u64_full(cell: &str) -> Result<u64, AdapterError> {
    let s = cell.trim();
    ensure_plain_decimal(s, false)?;
    s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid u64 '{cell}'")))
}
fn parse_i64(cell: &str, min: i64, max: i64) -> Result<i64, AdapterError> {
    let s = cell.trim();
    ensure_plain_decimal(s, true)?;
    let v: i64 = s.parse().map_err(|_| AdapterError::InvalidInput(format!("invalid signed int '{cell}'")))?;
    if v < min || v > max { return Err(AdapterError::InvalidInput(format!("value {v} out of range ({min}..{max})"))); }
    Ok(v)
}

fn parse_bytes(cell: &str) -> Result<Vec<u8>, AdapterError> {
    if let Some(hex) = cell.strip_prefix("0x").or_else(|| cell.strip_prefix("0X")) {
        if hex.len() % 2 != 0 {
            return Err(AdapterError::InvalidInput("hex bytes must have even length".into()));
        }
        let mut out = Vec::with_capacity(hex.len() / 2);
        let bytes = hex.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let h = decode_nibble(bytes[i])?;
            let l = decode_nibble(bytes[i + 1])?;
            out.push((h << 4) | l);
            i += 2;
        }
        Ok(out)
    } else {
        Ok(cell.as_bytes().to_vec())
    }
}

fn decode_nibble(b: u8) -> Result<u8, AdapterError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(AdapterError::InvalidInput("invalid hex digit".into())),
    }
}

fn encode_compare_const(cmp: &CsvCompare, f: &CsvField) -> Result<u16, AdapterError> {
    if let Some(b) = cmp.const_bool {
        return Ok(b as u16);
    }
    if let Some(v) = cmp.const_u64 {
        if v > u16::MAX as u64 {
            return Err(AdapterError::Mapping("const_u64 too large for v1 immediate compare (max u16)".into()));
        }
        return Ok(v as u16);
    }
    if let Some(s) = &cmp.const_utf8 {
        let mut words = Vec::new();
        push_bytes_le_words(s.as_bytes(), &mut words);
        if words.len() != 1 {
            return Err(AdapterError::Mapping(format!(
                "const_utf8 for field '{}' must encode to exactly 1 LE word in v1 (got {} words); use shorter constant or bytes compare",
                f.name,
                words.len()
            )));
        }
        return Ok(words[0]);
    }
    Err(AdapterError::Mapping(format!("comparison for field '{}' missing constant", cmp.field)))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let out = hasher.finalize();
    hex_encode(&out)
}

fn schema_hash(schema: &CsvSchema, mapping: &CsvMapping) -> Result<String, AdapterError> {
    #[derive(serde::Serialize)]
    struct Canonical<'a> {
        schema: &'a CsvSchema,
        mapping: &'a CsvMapping,
    }
    // Serialize with serde_json (map keys sorted by BTreeMap where used; struct fields are ordered).
    let bytes = serde_json::to_vec(&Canonical { schema, mapping })?;
    Ok(sha256_hex(&bytes))
}

// Make schema/mapping serializable for hashing (they derive Deserialize only; we add Serialize via wrappers where needed).
// Simpler: implement Serialize on the types used for hashing.
impl serde::Serialize for CsvSchema {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("CsvSchema", 5)?;
        st.serialize_field("has_header", &self.has_header)?;
        st.serialize_field("delimiter", &self.delimiter)?;
        st.serialize_field("record_order", &self.record_order)?;
        st.serialize_field("null_policy", &self.null_policy)?;
        st.serialize_field("fields", &self.fields)?;
        st.end()
    }
}
impl serde::Serialize for CsvField {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("CsvField", 4)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("type", &self.r#type)?;
        st.serialize_field("nullable", &self.nullable)?;
        st.serialize_field("max_bytes", &self.max_bytes)?;
        st.end()
    }
}
impl serde::Serialize for CsvType {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        let s = match self {
            CsvType::Bool => "bool", CsvType::U8 => "u8", CsvType::U16 => "u16", CsvType::U32 => "u32",
            CsvType::U64 => "u64", CsvType::I16 => "i16", CsvType::I32 => "i32", CsvType::I64 => "i64",
            CsvType::Bytes => "bytes", CsvType::Utf8 => "utf8",
        };
        serializer.serialize_str(s)
    }
}
impl serde::Serialize for RecordOrder {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        match self {
            RecordOrder::AsIs => serializer.serialize_str("as-is"),
            RecordOrder::ByKey(k) => {
                use serde::ser::SerializeMap;
                let mut m = serializer.serialize_map(Some(1))?;
                m.serialize_entry("by-key", k)?;
                m.end()
            }
        }
    }
}
impl serde::Serialize for NullPolicy {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        match self { NullPolicy::Error => serializer.serialize_str("error"), NullPolicy::Zero => serializer.serialize_str("zero") }
    }
}
impl serde::Serialize for CsvMapping {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("CsvMapping", 7)?;
        st.serialize_field("mode", &self.mode)?;
        st.serialize_field("domain_policy", &self.domain_policy)?;
        st.serialize_field("input_layout", &self.input_layout)?;
        st.serialize_field("load_fields", &self.load_fields)?;
        st.serialize_field("comparisons", &self.comparisons)?;
        st.serialize_field("pack_fields", &self.pack_fields)?;
        st.serialize_field("pack_as", &self.pack_as)?;
        st.end()
    }
}
impl serde::Serialize for CsvCompare {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where S: serde::Serializer {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("CsvCompare", 5)?;
        st.serialize_field("op", &self.op)?;
        st.serialize_field("field", &self.field)?;
        st.serialize_field("const_u64", &self.const_u64)?;
        st.serialize_field("const_utf8", &self.const_utf8)?;
        st.serialize_field("const_bool", &self.const_bool)?;
        st.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::types::{AdapterMode, InputLimits, LowerCtx};
    use crate::ir::Op;

    fn base_ctx(mode: AdapterMode) -> LowerCtx {
        LowerCtx {
            batch_id: 0,
            mode,
            limits: InputLimits::default(),
            input_layout: None,
            domain_policy: None,
        }
    }

    #[test]
    fn circuit_input_u32_matches_mem_guard_words() {
        let schema: CsvSchema = serde_json::from_str(r#"{
            "has_header": true, "delimiter": ",", "record_order":"as-is", "null_policy":"error",
            "fields":[{"name":"value","type":"u32","nullable":false}]
        }"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{
            "mode":"circuit-input",
            "input_layout":{"circuit":"circuits/mem_guard_block.txt","n1":32,"n2":32,"n3":33,"mapping":"load_arg0_words_le_to_party_input_bits"},
            "pack_fields":["value"], "pack_as":"u32_le_words"
        }"#).unwrap();
        let input = b"value\n3735928559\n"; // 0xDEADBEEF
        let out = lower_csv(&input[..], schema, mapping, &base_ctx(AdapterMode::CircuitInput)).unwrap();
        let loads: Vec<u16> = out.program.instrs.iter().filter(|i| i.op == Op::Load).map(|i| i.arg0).collect();
        assert_eq!(loads, vec![0xBEEF, 0xDEAD]);
        assert!(out.program.instrs.iter().any(|i| i.op == Op::RevealMac));
        assert_eq!(out.manifest.record_count, 1);
        assert_eq!(out.manifest.field_order, vec!["value".to_string()]);
    }

    #[test]
    fn semantic_emits_domain_aware_loads_and_compares() {
        let schema: CsvSchema = serde_json::from_str(r#"{
            "has_header": true, "delimiter": ",", "record_order":"as-is", "null_policy":"error",
            "fields":[
                {"name":"tx_id","type":"u32","nullable":false},
                {"name":"country","type":"utf8","nullable":false,"max_bytes":2},
                {"name":"is_vip","type":"bool","nullable":false}
            ]
        }"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{
            "mode":"semantic",
            "domain_policy":{"default_domain":"ss","by_field":{"country":"gc","is_vip":"gc"}},
            "load_fields":["tx_id","country","is_vip"],
            "comparisons":[
                {"op":"cmp_eq","field":"country","const_utf8":"ID"},
                {"op":"cmp_eq","field":"is_vip","const_bool":true}
            ]
        }"#).unwrap();
        let input = b"tx_id,country,is_vip\n1001,ID,true\n";
        let out = lower_csv(&input[..], schema, mapping, &base_ctx(AdapterMode::Semantic)).unwrap();
        let loads: Vec<_> = out.program.instrs.iter().filter(|i| i.op == Op::Load).collect();
        // tx_id u32 => 2 words (SS), country "ID" => 1 word (GC), is_vip => 1 word (GC)
        assert_eq!(loads.len(), 4);
        assert_eq!(loads[0].domain, Domain::Ss);
        assert_eq!(loads[1].domain, Domain::Ss);
        assert_eq!(loads[2].domain, Domain::Gc);
        assert_eq!(loads[2].arg0, u16::from_le_bytes([b'I', b'D']));
        assert_eq!(loads[3].domain, Domain::Gc);
        assert_eq!(loads[3].arg0, 1);
        let cmps: Vec<_> = out.program.instrs.iter().filter(|i| i.op == Op::CmpEq).collect();
        assert_eq!(cmps.len(), 2);
        assert!(cmps.iter().all(|i| i.domain == Domain::Gc));
    }

    #[test]
    fn missing_column_is_error() {
        let schema: CsvSchema = serde_json::from_str(r#"{
            "has_header": true, "delimiter": ",", "record_order":"as-is", "null_policy":"error",
            "fields":[{"name":"value","type":"u32","nullable":false}]
        }"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{
            "mode":"semantic", "load_fields":["value"], "comparisons":[]
        }"#).unwrap();
        let input = b"other\n1\n";
        let err = lower_csv(&input[..], schema, mapping, &base_ctx(AdapterMode::Semantic)).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("missing required column"), "{msg}");
    }
}
