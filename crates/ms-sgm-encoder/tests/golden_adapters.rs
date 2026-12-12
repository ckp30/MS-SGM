#[cfg(any(feature = "csv", feature = "sql", feature = "protobuf"))]
use sha2::{Digest, Sha256};
#[cfg(any(feature = "csv", feature = "sql", feature = "protobuf"))]
use ms_sgm_encoder::{pack_program, plan, BlockConfig, PlanConfig};

#[cfg(any(feature = "csv", feature = "sql", feature = "protobuf"))]
fn hash_blocks(blocks: &[[u8; 65536]]) -> String {
    let mut h = Sha256::new();
    for b in blocks {
        h.update(&b[..]);
    }
    h.finalize().iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(any(feature = "csv", feature = "sql", feature = "protobuf"))]
fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[cfg(feature = "csv")]
mod csv_golden {
    use super::*;
    use ms_sgm_encoder::adapters::csv::{lower_csv, CsvMapping, CsvSchema};
    use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};

    fn run(mode: AdapterMode, mapping_name: &str) -> (String, ms_sgm_encoder::AdapterManifest) {
        let schema: CsvSchema = serde_json::from_str(&std::fs::read_to_string(fixture("transfer.schema.json")).unwrap()).unwrap();
        let mapping: CsvMapping = serde_json::from_str(&std::fs::read_to_string(fixture(mapping_name)).unwrap()).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode, limits: InputLimits::default(), input_layout: mapping.input_layout.clone(), domain_policy: mapping.domain_policy.clone() };
        let f = std::fs::File::open(fixture("transfer.csv")).unwrap();
        let out = lower_csv(f, schema, mapping, &ctx).unwrap();
        let program = plan(out.program, &PlanConfig { max_ops_per_batch: 256, insert_mac_boundary: true });
        let blocks = pack_program(&program, &BlockConfig::default()).unwrap();
        (hash_blocks(&blocks), out.manifest)
    }

    #[test]
    fn csv_semantic_golden() {
        let (hash, manifest) = run(AdapterMode::Semantic, "transfer.semantic.mapping.json");
        assert_eq!(hash, "0be8d9fc9a402d9d2d8733674c7986ed00af6cc72bde3c732dcc473dc0cbc073");
        assert_eq!(manifest.input_commitment_hex, "4707b9191499c0507b720c11a2af14bc05085150318b4f7eca45574afd73bcd0");
        assert_eq!(manifest.schema_hash_hex, "c3221df1fb7828e6f12e8481b32712e7ef4d40b4672ca753c0598cd46c708ed6");
        assert_eq!(manifest.field_order, vec!["tx_id","amount_idr","fee_idr","country","is_vip"]);
    }

    #[test]
    fn csv_circuit_input_golden() {
        let (hash, manifest) = run(AdapterMode::CircuitInput, "transfer.circuit.mapping.json");
        assert_eq!(hash, "df486e65d94eaafddab70e2a879bed58f024af200cb264a5efc497be423c9e39");
        assert_eq!(manifest.input_commitment_hex, "4707b9191499c0507b720c11a2af14bc05085150318b4f7eca45574afd73bcd0");
        assert_eq!(manifest.schema_hash_hex, "e6bb0b0589e1a6cb22013aff52cde7587b381f732277fbe8cb2ef1685c2a3754");
    }

    #[test]
    fn mode_mismatch_rejected() {
        let schema: CsvSchema = serde_json::from_str(&std::fs::read_to_string(fixture("transfer.schema.json")).unwrap()).unwrap();
        let mapping: CsvMapping = serde_json::from_str(&std::fs::read_to_string(fixture("transfer.circuit.mapping.json")).unwrap()).unwrap();
        // mapping says circuit-input but we request semantic
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: mapping.input_layout.clone(), domain_policy: mapping.domain_policy.clone() };
        let err = lower_csv(std::fs::File::open(fixture("transfer.csv")).unwrap(), schema, mapping, &ctx).unwrap_err().to_string();
        assert!(err.contains("mode mismatch"), "{err}");
    }

    #[test]
    fn duplicate_field_rejected() {
        let schema: CsvSchema = serde_json::from_str(r#"{"has_header":true,"delimiter":",","record_order":"as-is","null_policy":"error","fields":[{"name":"v","type":"u16","nullable":false},{"name":"v","type":"u16","nullable":false}]}"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{"mode":"semantic","load_fields":["v"],"comparisons":[]}"#).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: None, domain_policy: None };
        let err = lower_csv(std::io::Cursor::new("v\n1\n"), schema, mapping, &ctx).unwrap_err().to_string();
        assert!(err.contains("duplicate field name"), "{err}");
    }

    #[test]
    fn unknown_field_rejected() {
        let schema: CsvSchema = serde_json::from_str(r#"{"has_header":true,"delimiter":",","record_order":"as-is","null_policy":"error","fields":[{"name":"v","type":"u16","nullable":false}]}"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{"mode":"semantic","load_fields":["nope"],"comparisons":[]}"#).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: None, domain_policy: None };
        let err = lower_csv(std::io::Cursor::new("v\n1\n"), schema, mapping, &ctx).unwrap_err().to_string();
        assert!(err.contains("unknown field"), "{err}");
    }

    #[test]
    fn non_canonical_number_rejected() {
        let schema: CsvSchema = serde_json::from_str(r#"{"has_header":true,"delimiter":",","record_order":"as-is","null_policy":"error","fields":[{"name":"v","type":"u32","nullable":false}]}"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{"mode":"semantic","load_fields":["v"],"comparisons":[]}"#).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: None, domain_policy: None };
        for bad in ["1e3", "+1", "01a", "1.0"] {
            let input = format!("v\n{bad}\n");
            let err = lower_csv(std::io::Cursor::new(input), schema.clone(), mapping.clone(), &ctx).unwrap_err().to_string();
            assert!(err.contains("non-canonical numeric") || err.contains("invalid"), "bad={bad} err={err}");
        }
    }

    #[test]
    fn over_limit_rejected() {
        let schema: CsvSchema = serde_json::from_str(r#"{"has_header":true,"delimiter":",","record_order":"as-is","null_policy":"error","fields":[{"name":"v","type":"u16","nullable":false}]}"#).unwrap();
        let mapping: CsvMapping = serde_json::from_str(r#"{"mode":"semantic","load_fields":["v"],"comparisons":[]}"#).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits { max_input_bytes: 8*1024*1024, max_records: 1, max_fields: 1024, max_field_bytes: 64*1024 }, input_layout: None, domain_policy: None };
        let err = lower_csv(std::io::Cursor::new("v\n1\n2\n"), schema, mapping, &ctx).unwrap_err().to_string();
        assert!(err.contains("too many records"), "{err}");
    }
}

#[cfg(feature = "sql")]
mod sql_golden {
    use super::*;
    use ms_sgm_encoder::adapters::sql::{lower_sql_result_set, SqlMapping, SqlSchema};
    use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};

    #[test]
    fn sql_semantic_golden_matches_csv_semantic() {
        let schema: SqlSchema = serde_json::from_str(&std::fs::read_to_string(fixture("sql.schema.json")).unwrap()).unwrap();
        let mapping: SqlMapping = serde_json::from_str(&std::fs::read_to_string(fixture("sql.mapping.json")).unwrap()).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: None, domain_policy: mapping.domain_policy.clone() };
        let f = std::fs::File::open(fixture("sql_result.json")).unwrap();
        let out = lower_sql_result_set(f, schema, mapping, &ctx).unwrap();
        let program = plan(out.program, &PlanConfig { max_ops_per_batch: 256, insert_mac_boundary: true });
        let blocks = pack_program(&program, &BlockConfig::default()).unwrap();
        let hash = hash_blocks(&blocks);
        // Same semantic lowering as CSV -> identical bytecode
        assert_eq!(hash, "0be8d9fc9a402d9d2d8733674c7986ed00af6cc72bde3c732dcc473dc0cbc073");
        assert_eq!(out.manifest.input_commitment_hex, "ba3ba8dcaa069e284c3649cefab2dba80614c69c37bd2a08eb7afe9e4a0d9d02");
    }
}

#[cfg(feature = "protobuf")]
mod protobuf_golden {
    use super::*;
    use ms_sgm_encoder::adapters::protobuf::{lower_protobuf, ProtoMapping, ProtoSchema};
    use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};

    #[test]
    fn protobuf_semantic_golden_and_tag_canonicalization() {
        let schema: ProtoSchema = serde_json::from_str(&std::fs::read_to_string(fixture("proto.schema.json")).unwrap()).unwrap();
        let mapping: ProtoMapping = serde_json::from_str(&std::fs::read_to_string(fixture("proto.mapping.json")).unwrap()).unwrap();
        let ctx = LowerCtx { batch_id: 0, mode: AdapterMode::Semantic, limits: InputLimits::default(), input_layout: None, domain_policy: mapping.domain_policy.clone() };
        let f = std::fs::File::open(fixture("proto_msg.json")).unwrap();
        let out = lower_protobuf(f, schema, mapping, &ctx).unwrap();
        let program = plan(out.program, &PlanConfig { max_ops_per_batch: 256, insert_mac_boundary: true });
        let blocks = pack_program(&program, &BlockConfig::default()).unwrap();
        let hash = hash_blocks(&blocks);
        assert_eq!(hash, "0be8d9fc9a402d9d2d8733674c7986ed00af6cc72bde3c732dcc473dc0cbc073");
        assert_eq!(out.manifest.field_order, vec!["tx_id","amount_idr","fee_idr","country","is_vip"]);
        assert_eq!(out.manifest.input_commitment_hex, "fc94f011486da8682e18cc0b9605b9828bd8b73c56ce394d22513f5f5b4967c3");
    }
}
