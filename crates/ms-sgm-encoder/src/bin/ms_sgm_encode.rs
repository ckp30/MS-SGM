use ms_sgm_encoder::adapters::bank_transfer::{lower_bank_transfer, BankTransfer};
use ms_sgm_encoder::adapters::mem_guard::{lower_mem_guard_u32, MEM_GUARD_CIRCUIT, MEM_GUARD_N1, MEM_GUARD_N2, MEM_GUARD_N3};
use ms_sgm_encoder::adapters::raw_bytes::lower_raw_bytes;
use ms_sgm_encoder::{pack_program, plan, write_msgm_file, BlockConfig, PlanConfig};
use std::env;
use std::fs;
use std::path::PathBuf;

fn arg_value(args: &[String], name: &str) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            return args.get(i + 1).cloned();
        }
        i += 1;
    }
    None
}

fn usage() {
    eprintln!("ms-sgm-encode - MS-SGM Layer 1 encoder/adaptor (data -> .msgm)");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  ms-sgm-encode raw --input <file|-> --output <out.msgm> [--batch-size N]");
    eprintln!("  ms-sgm-encode bank-transfer --input <tx.json> --output <out.msgm> [--batch-size N]");
    eprintln!("  ms-sgm-encode mem-guard --value <u32> --output <out.msgm> [--batch-size N]");
    eprintln!("  ms-sgm-encode csv --input <data.csv|-> --schema <schema.json> --mapping <mapping.json> --mode <circuit-input|semantic> --output <out.msgm> [--batch-size N] [--max-records N] [--max-bytes N] [--max-field-bytes N]");
    eprintln!("  ms-sgm-encode sql --input <result.json|-> --schema <schema.json> --mapping <mapping.json> --mode <circuit-input|semantic> --output <out.msgm> [--batch-size N] [--max-records N] [--max-bytes N] [--max-field-bytes N]");
    eprintln!("  ms-sgm-encode protobuf --input <message.json|-> --schema <schema.json> --mapping <mapping.json> --mode <circuit-input|semantic> --output <out.msgm> [--batch-size N] [--max-records N] [--max-bytes N] [--max-field-bytes N]");
    eprintln!("  ms-sgm-encode avro --input <record.json|-> --schema <schema.json> --mapping <mapping.json> --mode <circuit-input|semantic> --output <out.msgm> [--batch-size N] [--max-records N] [--max-bytes N] [--max-field-bytes N]");
    eprintln!();
    eprintln!("mem-guard emits a bytecode block consistent with the mem_guard circuit:");
    eprintln!("  circuit: {MEM_GUARD_CIRCUIT} (n1={MEM_GUARD_N1}, n2={MEM_GUARD_N2}, n3={MEM_GUARD_N3})");
    eprintln!("  mapping: LOAD.arg0 words (LE) -> party input bits (LE)");
    eprintln!();
    eprintln!("csv adapter (feature \"csv\"): schema-driven CSV lowering.");
    eprintln!("  modes: circuit-input (LOAD words for circuit input) | semantic (domain-aware IR)");
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        usage();
        std::process::exit(2);
    }
    if args[1] == "--version" || args[1] == "-V" {
        println!("ms-sgm-encode {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args[1] == "--help" || args[1] == "-h" {
        usage();
        return;
    }
    let cmd = args[1].as_str();
    let input = arg_value(&args, "--input");
    let output = arg_value(&args, "--output");
    let batch_size: usize = arg_value(&args, "--batch-size").and_then(|v| v.parse().ok()).unwrap_or(256);
    let max_records: u64 = arg_value(&args, "--max-records").and_then(|v| v.parse().ok()).unwrap_or(100_000);
    let max_bytes: usize = arg_value(&args, "--max-bytes").and_then(|v| v.parse().ok()).unwrap_or(8 * 1024 * 1024);
    let max_field_bytes: usize = arg_value(&args, "--max-field-bytes").and_then(|v| v.parse().ok()).unwrap_or(64 * 1024);
    // Used by feature-gated adapter branches (csv/sql/protobuf); keep bindings stable.
    let _ = (max_records, max_bytes, max_field_bytes);

    let (output,) = match (output,) {
        (Some(o),) => (o,),
        _ => {
            usage();
            std::process::exit(2);
        }
    };

    let plan_cfg = PlanConfig {
        max_ops_per_batch: batch_size,
        insert_mac_boundary: true,
    };

    #[allow(unused_mut)]
    let mut adapter_manifest: Option<ms_sgm_encoder::AdapterManifest> = None;
    let mut legacy_manifest: Option<serde_json::Value> = None;

    let mut input_label: Option<String> = None;
    let program = match cmd {
        "raw" => {
            let input = input.clone().unwrap_or_else(|| { usage(); std::process::exit(2); });
            let bytes = if input == "-" {
                use std::io::Read;
                let mut buf = Vec::new();
                std::io::stdin().read_to_end(&mut buf).expect("read stdin");
                buf
            } else {
                fs::read(&input).expect("read input file")
            };
            input_label = Some(input);
            let p = lower_raw_bytes(&bytes, 0);
            plan(p, &plan_cfg)
        }
        "bank-transfer" => {
            let input = input.clone().unwrap_or_else(|| { usage(); std::process::exit(2); });
            let text = fs::read_to_string(&input).expect("read input json");
            let value: serde_json::Value = serde_json::from_str(&text).expect("parse json");
            let tx = BankTransfer::from_example_json(&value).unwrap_or_else(|| {
                eprintln!("invalid bank transfer JSON shape (expected example schema)");
                std::process::exit(2);
            });
            input_label = Some(input);
            let p = lower_bank_transfer(&tx);
            plan(p, &plan_cfg)
        }
        "mem-guard" => {
            let value: u32 = arg_value(&args, "--value")
                .and_then(|v| if let Some(hex) = v.strip_prefix("0x") { u32::from_str_radix(hex, 16).ok() } else { v.parse().ok() })
                .unwrap_or_else(|| {
                    eprintln!("mem-guard requires --value <u32|0xHEX>");
                    std::process::exit(2);
                });
            let p = lower_mem_guard_u32(value, 0);
            legacy_manifest = Some(serde_json::json!({
                "circuit": MEM_GUARD_CIRCUIT,
                "n1": MEM_GUARD_N1,
                "n2": MEM_GUARD_N2,
                "n3": MEM_GUARD_N3,
                "mapping": "load_arg0_words_le_to_party_input_bits",
                "input_words_le": [value & 0xFFFF, (value >> 16) & 0xFFFF],
            }));
            plan(p, &plan_cfg)
        }
        "generic" => {
            let input = input.clone().unwrap_or_else(|| { usage(); std::process::exit(2); });
            let text = fs::read_to_string(&input).expect("read input json");
            let ops: Vec<ms_sgm_encoder::adapters::generic::OpSpec> = serde_json::from_str(&text).expect("parse generic ops json");
            input_label = Some(input);
            let p = ms_sgm_encoder::adapters::generic::lower_generic_ops(&ops);
            plan(p, &plan_cfg)
        }
        "csv" => {
            #[cfg(not(feature = "csv"))]
            {
                eprintln!("csv adapter not enabled; rebuild with: cargo build -p ms-sgm-encoder --features csv");
                std::process::exit(2);
            }
            #[cfg(feature = "csv")]
            {
                use ms_sgm_encoder::adapters::csv::{lower_csv, CsvMapping, CsvSchema};
                use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};

                let input = input.clone().unwrap_or_else(|| { eprintln!("csv requires --input <file|->"); usage(); std::process::exit(2); });
                let schema_path = arg_value(&args, "--schema").unwrap_or_else(|| { eprintln!("csv requires --schema <schema.json>"); usage(); std::process::exit(2); });
                let mapping_path = arg_value(&args, "--mapping").unwrap_or_else(|| { eprintln!("csv requires --mapping <mapping.json>"); usage(); std::process::exit(2); });
                let mode_str = arg_value(&args, "--mode").unwrap_or_else(|| "semantic".to_string());
                let mode = match mode_str.as_str() {
                    "circuit-input" | "circuit_input" | "circuit" => AdapterMode::CircuitInput,
                    "semantic" => AdapterMode::Semantic,
                    other => { eprintln!("unknown csv mode '{other}' (expected circuit-input|semantic)"); std::process::exit(2); }
                };

                let schema_text = fs::read_to_string(&schema_path).expect("read schema json");
                let schema: CsvSchema = serde_json::from_str(&schema_text).expect("parse csv schema json");
                let mapping_text = fs::read_to_string(&mapping_path).expect("read mapping json");
                let mapping: CsvMapping = serde_json::from_str(&mapping_text).expect("parse csv mapping json");

                let ctx = LowerCtx {
                    batch_id: 0,
                    mode,
                    limits: InputLimits { max_input_bytes: max_bytes, max_records, max_fields: 1024, max_field_bytes },
                    input_layout: mapping.input_layout.clone(),
                    domain_policy: mapping.domain_policy.clone(),
                };

                let out = if input == "-" {
                    lower_csv(std::io::stdin(), schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("csv adapter error: {e}"); std::process::exit(2); })
                } else {
                    let f = fs::File::open(&input).expect("open csv input");
                    lower_csv(f, schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("csv adapter error: {e}"); std::process::exit(2); })
                };

                input_label = Some(input);
                adapter_manifest = Some(out.manifest);
                plan(out.program, &plan_cfg)
            }
        }
        "sql" => {
            #[cfg(not(feature = "sql"))]
            {
                eprintln!("sql adapter not enabled; rebuild with: cargo build -p ms-sgm-encoder --features sql");
                std::process::exit(2);
            }
            #[cfg(feature = "sql")]
            {
                use ms_sgm_encoder::adapters::sql::{lower_sql_result_set, SqlMapping, SqlSchema};
                use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};
                let input = input.clone().unwrap_or_else(|| { eprintln!("sql requires --input <result.json|->"); usage(); std::process::exit(2); });
                let schema_path = arg_value(&args, "--schema").unwrap_or_else(|| { eprintln!("sql requires --schema <schema.json>"); usage(); std::process::exit(2); });
                let mapping_path = arg_value(&args, "--mapping").unwrap_or_else(|| { eprintln!("sql requires --mapping <mapping.json>"); usage(); std::process::exit(2); });
                let mode_str = arg_value(&args, "--mode").unwrap_or_else(|| "semantic".to_string());
                let mode = match mode_str.as_str() {
                    "circuit-input" | "circuit_input" | "circuit" => AdapterMode::CircuitInput,
                    "semantic" => AdapterMode::Semantic,
                    other => { eprintln!("unknown sql mode '{other}' (expected circuit-input|semantic)"); std::process::exit(2); }
                };
                let schema: SqlSchema = serde_json::from_str(&fs::read_to_string(&schema_path).expect("read schema json")).expect("parse sql schema json");
                let mapping: SqlMapping = serde_json::from_str(&fs::read_to_string(&mapping_path).expect("read mapping json")).expect("parse sql mapping json");
                let ctx = LowerCtx { batch_id: 0, mode, limits: InputLimits { max_input_bytes: max_bytes, max_records, max_fields: 1024, max_field_bytes }, input_layout: mapping.input_layout.clone(), domain_policy: mapping.domain_policy.clone() };
                let out = if input == "-" {
                    lower_sql_result_set(std::io::stdin(), schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("sql adapter error: {e}"); std::process::exit(2); })
                } else {
                    let f = fs::File::open(&input).expect("open sql input");
                    lower_sql_result_set(f, schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("sql adapter error: {e}"); std::process::exit(2); })
                };
                input_label = Some(input);
                adapter_manifest = Some(out.manifest);
                plan(out.program, &plan_cfg)
            }
        }
        "protobuf" => {
            #[cfg(not(feature = "protobuf"))]
            {
                eprintln!("protobuf adapter not enabled; rebuild with: cargo build -p ms-sgm-encoder --features protobuf");
                std::process::exit(2);
            }
            #[cfg(feature = "protobuf")]
            {
                use ms_sgm_encoder::adapters::protobuf::{lower_protobuf, ProtoMapping, ProtoSchema};
                use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};
                let input = input.clone().unwrap_or_else(|| { eprintln!("protobuf requires --input <message.json|->"); usage(); std::process::exit(2); });
                let schema_path = arg_value(&args, "--schema").unwrap_or_else(|| { eprintln!("protobuf requires --schema <schema.json>"); usage(); std::process::exit(2); });
                let mapping_path = arg_value(&args, "--mapping").unwrap_or_else(|| { eprintln!("protobuf requires --mapping <mapping.json>"); usage(); std::process::exit(2); });
                let mode_str = arg_value(&args, "--mode").unwrap_or_else(|| "semantic".to_string());
                let mode = match mode_str.as_str() {
                    "circuit-input" | "circuit_input" | "circuit" => AdapterMode::CircuitInput,
                    "semantic" => AdapterMode::Semantic,
                    other => { eprintln!("unknown protobuf mode '{other}' (expected circuit-input|semantic)"); std::process::exit(2); }
                };
                let schema: ProtoSchema = serde_json::from_str(&fs::read_to_string(&schema_path).expect("read schema json")).expect("parse protobuf schema json");
                let mapping: ProtoMapping = serde_json::from_str(&fs::read_to_string(&mapping_path).expect("read mapping json")).expect("parse protobuf mapping json");
                let ctx = LowerCtx { batch_id: 0, mode, limits: InputLimits { max_input_bytes: max_bytes, max_records, max_fields: 1024, max_field_bytes }, input_layout: mapping.input_layout.clone(), domain_policy: mapping.domain_policy.clone() };
                let out = if input == "-" {
                    lower_protobuf(std::io::stdin(), schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("protobuf adapter error: {e}"); std::process::exit(2); })
                } else {
                    let f = fs::File::open(&input).expect("open protobuf input");
                    lower_protobuf(f, schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("protobuf adapter error: {e}"); std::process::exit(2); })
                };
                input_label = Some(input);
                adapter_manifest = Some(out.manifest);
                plan(out.program, &plan_cfg)
            }
        }
        "avro" => {
            #[cfg(not(feature = "avro"))]
            {
                eprintln!("avro adapter not enabled; rebuild with: cargo build -p ms-sgm-encoder --features avro");
                std::process::exit(2);
            }
            #[cfg(feature = "avro")]
            {
                use ms_sgm_encoder::adapters::avro::{lower_avro, AvroMapping, AvroSchema};
                use ms_sgm_encoder::adapters::types::{AdapterMode, InputLimits, LowerCtx};
                let input = input.clone().unwrap_or_else(|| { eprintln!("avro requires --input <record.json|->"); usage(); std::process::exit(2); });
                let schema_path = arg_value(&args, "--schema").unwrap_or_else(|| { eprintln!("avro requires --schema <schema.json>"); usage(); std::process::exit(2); });
                let mapping_path = arg_value(&args, "--mapping").unwrap_or_else(|| { eprintln!("avro requires --mapping <mapping.json>"); usage(); std::process::exit(2); });
                let mode_str = arg_value(&args, "--mode").unwrap_or_else(|| "semantic".to_string());
                let mode = match mode_str.as_str() {
                    "circuit-input" | "circuit_input" | "circuit" => AdapterMode::CircuitInput,
                    "semantic" => AdapterMode::Semantic,
                    other => { eprintln!("unknown avro mode '{other}' (expected circuit-input|semantic)"); std::process::exit(2); }
                };
                let schema: AvroSchema = serde_json::from_str(&fs::read_to_string(&schema_path).expect("read schema json")).expect("parse avro schema json");
                let mapping: AvroMapping = serde_json::from_str(&fs::read_to_string(&mapping_path).expect("read mapping json")).expect("parse avro mapping json");
                let ctx = LowerCtx { batch_id: 0, mode, limits: InputLimits { max_input_bytes: max_bytes, max_records, max_fields: 1024, max_field_bytes }, input_layout: mapping.input_layout.clone(), domain_policy: mapping.domain_policy.clone() };
                let out = if input == "-" {
                    lower_avro(std::io::stdin(), schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("avro adapter error: {e}"); std::process::exit(2); })
                } else {
                    let f = fs::File::open(&input).expect("open avro input");
                    lower_avro(f, schema, mapping, &ctx).unwrap_or_else(|e| { eprintln!("avro adapter error: {e}"); std::process::exit(2); })
                };
                input_label = Some(input);
                adapter_manifest = Some(out.manifest);
                plan(out.program, &plan_cfg)
            }
        }
        "help" | "--help" | "-h" => {
            usage();
            return;
        }
        other => {
            eprintln!("unknown command: {other}");
            usage();
            std::process::exit(2);
        }
    };

    let blocks = pack_program(&program, &BlockConfig::default()).expect("pack program");
    let out_path = PathBuf::from(&output);
    write_msgm_file(&out_path, &blocks).expect("write msgm");

    // Emit sidecar manifest for circuit consistency / adapter provenance.
    if let Some(manifest) = adapter_manifest {
        let encoding = ms_sgm_encoder::EncodingInfo {
            instr_count: program.instrs.len(),
            blocks: blocks.len(),
            batch_size,
            bytes: blocks.len() * 65536,
        };
        let mut manifest_path = out_path.clone();
        manifest_path.set_extension("manifest.json");
        let body = serde_json::to_vec_pretty(&manifest.to_json_value(&encoding)).expect("manifest json");
        fs::write(&manifest_path, body).expect("write manifest");
        println!("manifest: {}", manifest_path.display());
    } else if let Some(mut manifest) = legacy_manifest {
        if let Some(obj) = manifest.as_object_mut() {
            obj.insert("encoding".into(), serde_json::json!({"instr_count": program.instrs.len(), "blocks": blocks.len(), "batch_size": batch_size, "bytes": blocks.len()*65536}));
        }
        let mut manifest_path = out_path.clone();
        manifest_path.set_extension("manifest.json");
        let body = serde_json::to_vec_pretty(&manifest).expect("manifest json");
        fs::write(&manifest_path, body).expect("write manifest");
        println!("manifest: {}", manifest_path.display());
    }

    println!("ok");
    println!("command: {cmd}");
    if let Some(inp) = input_label { println!("input: {inp}"); }
    println!("output: {}", out_path.display());
    println!("instrs: {}", program.instrs.len());
    println!("blocks: {} ({} bytes)", blocks.len(), blocks.len() * 65536);
}
