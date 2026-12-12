use ms_sgm_host::bytecode::{build_block_into, BlockHeader, BlockReader, Instruction, OpCode};
use ms_sgm_host::hal::HardwareProfile;
use ms_sgm_host::memory::{StreamingWireBuffer, WIRE_BUFFER_SIZE};
use ms_sgm_host::silent_ot::{OtMode, SilentOtConfig, SilentOtSession};
use ms_sgm_host::transport::{TransportBackend, TransportConfig, TransportHandle};
use ms_sgm_host::{EngineConfig, MaliciousEngine};
use std::env;
use std::fs::File;
use std::io::{self, Read};
use std::time::Instant;

/// Streaming driver for MS-SGM.
///
/// Modes:
/// - Generate N dummy blocks:  --blocks <N>
/// - Read blocks from file:    --input <path>
/// - Read blocks from stdin:   --stdin
///
/// The same 64KB buffer is reused for every block (O(1) memory contract).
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

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn print_version() {
    let mode = if cfg!(feature = "emp-ffi") { "emp-ffi" } else { "stub" };
    println!("stream_driver {} ({mode})", env!("CARGO_PKG_VERSION"));
}

fn main() {
    env_logger::init();
    let args: Vec<String> = env::args().collect();
    if has_flag(&args, "--version") || has_flag(&args, "-V") { print_version(); return; }

    let mut blocks: u64 = 0;
    let mut input: Option<String> = None;
    let mut use_stdin = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--blocks" => {
                i += 1;
                blocks = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            }
            "--input" => {
                i += 1;
                input = args.get(i).cloned();
            }
            "--stdin" => use_stdin = true,
            "--help" | "-h" => {
                eprintln!("Usage: stream_driver (--blocks N | --input FILE | --stdin) [--ot-seed-exchange] [--ot-port N] [--transport tcp|uring]");
                eprintln!("       stream_driver --version");
                eprintln!("Env: MS_SGM_PARTY, MS_SGM_PORT, MS_SGM_PEER_IP, MS_SGM_OT_SEED_EXCHANGE, MS_SGM_OT_PORT, MS_SGM_CIRCUIT_PATH");
                return;
            }
            _ => {}
        }
        i += 1;
    }

    let profile = HardwareProfile::detect();
    eprintln!("[driver] hardware: {}", profile.summary());

    let party: i32 = arg_value(&args, "--party")
        .or_else(|| env::var("MS_SGM_PARTY").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let port: u16 = arg_value(&args, "--port")
        .or_else(|| env::var("MS_SGM_PORT").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(9000);
    let ip = arg_value(&args, "--peer")
        .or_else(|| env::var("MS_SGM_PEER_IP").ok())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let ot_seed_exchange = has_flag(&args, "--ot-seed-exchange")
        || env::var("MS_SGM_OT_SEED_EXCHANGE").ok().as_deref() == Some("1");
    let ot_port: u16 = arg_value(&args, "--ot-port")
        .or_else(|| env::var("MS_SGM_OT_PORT").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(port.saturating_add(100));
    let transport_backend = match arg_value(&args, "--transport").as_deref() {
        Some("tcp") => TransportBackend::StdTcp,
        Some("uring") => TransportBackend::IoUring,
        _ => TransportBackend::StdTcp,
    };

    let ot_session = if ot_seed_exchange {
        let mut tcfg = TransportConfig::default();
        tcfg.backend = transport_backend;
        tcfg.peer = ip.clone();
        tcfg.port = ot_port;
        eprintln!("[driver] OT seed exchange on port {ot_port} backend={:?}", tcfg.backend);
        let mut transport = if party == 1 {
            TransportHandle::listen(&tcfg).unwrap_or_else(|e| {
                eprintln!("[driver] OT transport listen failed: {e}");
                std::process::exit(2);
            })
        } else {
            TransportHandle::connect(&tcfg).unwrap_or_else(|e| {
                eprintln!("[driver] OT transport connect failed: {e}");
                std::process::exit(2);
            })
        };
        let session = SilentOtSession::establish(
            party,
            SilentOtConfig { mode: OtMode::SilentFerret, preexpand_ots: 1_000_000 },
            &mut transport,
        )
        .unwrap_or_else(|e| {
            eprintln!("[driver] OT seed exchange failed: {e}");
            std::process::exit(2);
        });
        eprintln!("[driver] OT seed exchanged (mode={:?}, seed=32B redacted)", session.config.mode);
        Some(session)
    } else {
        None
    };

    let mut cfg = EngineConfig::new(party, port, ip);
    cfg.ot_mode = OtMode::SilentFerret;
    let mut engine = match MaliciousEngine::new_with_config(&cfg, ot_session.as_ref()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[driver] init failed: {e}");
            std::process::exit(2);
        }
    };

    // Single fixed buffer: O(1) memory.
    let mut buf = StreamingWireBuffer::new();
    let start = Instant::now();
    let mut processed: u64 = 0;

    let result = if let Some(path) = input {
        let f = File::open(&path).unwrap_or_else(|e| {
            eprintln!("[driver] cannot open {path}: {e}");
            std::process::exit(2);
        });
        stream_from_reader(f, &mut engine, &mut buf, &mut processed)
    } else if use_stdin {
        stream_from_reader(io::stdin().lock(), &mut engine, &mut buf, &mut processed)
    } else {
        let total = if blocks == 0 { 1 } else { blocks };
        stream_generated(total, &mut engine, &mut buf, &mut processed)
    };

    let elapsed = start.elapsed();
    match result {
        Ok(()) => {
            buf.wipe_in_place();
            eprintln!(
                "[driver] OK: processed={} blocks ({} bytes) in {:.3}s, buffer={}B (O(1))",
                processed,
                processed * WIRE_BUFFER_SIZE as u64,
                elapsed.as_secs_f64(),
                WIRE_BUFFER_SIZE
            );
            engine.shutdown();
        }
        Err(e) => {
            // engine already wiped on fail-stop; wipe again defensively.
            buf.wipe_in_place();
            eprintln!("[driver] FAIL-STOP after {} blocks: {e}", processed);
            std::process::exit(1);
        }
    }
}

fn stream_generated(
    total: u64,
    engine: &mut MaliciousEngine,
    buf: &mut StreamingWireBuffer,
    processed: &mut u64,
) -> Result<(), ms_sgm_host::EngineError> {
    let ins = [Instruction {
        opcode: OpCode::Nop as u8,
        domain: 0,
        batch_id: 0,
        dst_wire: 0,
        arg0: 0,
    }];
    for block_id in 0..total {
        let last = block_id + 1 == total;
        // Build directly into the reusable buffer (O(1): no extra 64KB copy).
        build_block_into(buf.as_mut_slice(), block_id as u32, &ins, last);
        engine.evaluate_block(buf)?;
        *processed += 1;
        if *processed % 100_000 == 0 {
            eprintln!("[driver] progress: {} blocks", *processed);
        }
    }
    Ok(())
}

fn stream_from_reader<R: Read>(
    r: R,
    engine: &mut MaliciousEngine,
    buf: &mut StreamingWireBuffer,
    processed: &mut u64,
) -> Result<(), ms_sgm_host::EngineError> {
    let mut reader = BlockReader::new(r);
    // We need a fixed [u8; 65536] for BlockReader; reuse the same backing array.
    // Copy into the engine buffer after validation.
    let mut tmp = [0u8; WIRE_BUFFER_SIZE];
    loop {
        let has = reader.read_into(&mut tmp).map_err(|e| {
            eprintln!("[driver] bytecode read error: {e}");
            // Map to engine error class via fail-stop path; wipe is done by caller.
            ms_sgm_host::EngineError::Engine(-10)
        })?;
        if !has {
            break;
        }
        let _hdr = BlockHeader::decode(&tmp).ok();
        buf.as_mut_slice().copy_from_slice(&tmp);
        engine.evaluate_block(buf)?;
        *processed += 1;
    }
    Ok(())
}
