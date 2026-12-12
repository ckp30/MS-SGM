use ms_sgm_host::hal::HardwareProfile;
use ms_sgm_host::memory::StreamingWireBuffer;
use ms_sgm_host::silent_ot::{OtMode, SilentOtConfig, SilentOtSession};
use ms_sgm_host::transport::{TransportBackend, TransportConfig, TransportHandle};
use ms_sgm_host::{EngineConfig, MaliciousEngine};
use std::env;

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
    println!("ms-sgm-host {} ({mode})", env!("CARGO_PKG_VERSION"));
}

fn print_help() {
    eprintln!("Usage: ms-sgm-host [--party N] [--port N] [--peer IP] [--ot-seed-exchange] [--ot-port N] [--transport tcp|uring]");
    eprintln!("       ms-sgm-host --version");
    eprintln!("Env: MS_SGM_PARTY, MS_SGM_PORT, MS_SGM_PEER_IP, MS_SGM_OT_SEED_EXCHANGE, MS_SGM_OT_PORT, MS_SGM_CIRCUIT_PATH");
}

fn main() {
    env_logger::init();
    let args: Vec<String> = env::args().collect();
    if has_flag(&args, "--version") || has_flag(&args, "-V") { print_version(); return; }
    if has_flag(&args, "--help") || has_flag(&args, "-h") { print_help(); return; }

    let profile = HardwareProfile::detect();
    eprintln!("[ms-sgm] hardware profile: {}", profile.summary());

    // Minimal demo wiring. Real usage feeds 64 KB micro-bytecode blocks from the
    // compiler/frontend (Layer 1) through the engine in a streaming loop.
    let party: i32 = arg_value(&args, "--party")
        .or_else(|| env::var("MS_SGM_PARTY").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(1); // 1=ALICE, 2=BOB (emp convention)
    let port: u16 = arg_value(&args, "--port")
        .or_else(|| env::var("MS_SGM_PORT").ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(9000);
    let ip = arg_value(&args, "--peer")
        .or_else(|| env::var("MS_SGM_PEER_IP").ok())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let ot_seed_exchange = has_flag(&args, "--ot-seed-exchange");
    let ot_port: u16 = arg_value(&args, "--ot-port")
        .and_then(|v| v.parse().ok())
        .unwrap_or(port.saturating_add(100));
    let transport_backend = match arg_value(&args, "--transport").as_deref() {
        Some("tcp") => TransportBackend::StdTcp,
        Some("uring") => TransportBackend::IoUring,
        _ => TransportBackend::StdTcp,
    };

    eprintln!("[ms-sgm] init party={party} port={port} peer={ip} ot_seed_exchange={ot_seed_exchange}");

    let ot_session = if ot_seed_exchange {
        let mut tcfg = TransportConfig::default();
        tcfg.backend = transport_backend;
        tcfg.peer = ip.clone();
        tcfg.port = ot_port;
        eprintln!("[ms-sgm] OT seed exchange on port {ot_port} backend={:?} (role={})", tcfg.backend, party);
        let mut transport = if party == 1 {
            // ALICE listens (matches EMP convention).
            TransportHandle::listen(&tcfg).unwrap_or_else(|e| {
                eprintln!("[ms-sgm] OT transport listen failed: {e}");
                std::process::exit(2);
            })
        } else {
            TransportHandle::connect(&tcfg).unwrap_or_else(|e| {
                eprintln!("[ms-sgm] OT transport connect failed: {e}");
                std::process::exit(2);
            })
        };
        let session = SilentOtSession::establish(
            party,
            SilentOtConfig {
                mode: OtMode::SilentFerret,
                preexpand_ots: 1_000_000,
            },
            &mut transport,
        )
        .unwrap_or_else(|e| {
            eprintln!("[ms-sgm] OT seed exchange failed: {e}");
            std::process::exit(2);
        });
        eprintln!("[ms-sgm] OT seed exchanged (mode={:?}, seed=32B redacted)", session.config.mode);
        Some(session)
    } else {
        None
    };

    let mut cfg = EngineConfig::new(party, port, ip.clone());
    cfg.ot_mode = OtMode::SilentFerret;
    let mut engine = match MaliciousEngine::new_with_config(&cfg, ot_session.as_ref()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("[ms-sgm] init failed: {e}");
            eprintln!("[ms-sgm] note: build with real EMP backend (MS_SGM_USE_EMP=1) and a peer running.");
            std::process::exit(2);
        }
    };

    let mut buf = StreamingWireBuffer::new();
    // Placeholder: in production this loop reads 64 KB micro-bytecode blocks
    // from the Layer 1 compiler stream and recycles the same buffer (O(1)).
    match engine.evaluate_block(&mut buf) {
        Ok(()) => {
            eprintln!("[ms-sgm] block evaluated; MAC valid; output held until batch release");
            // Explicit wipe after consuming output (defense-in-depth).
            buf.wipe_in_place();
        }
        Err(e) => {
            // Engine already wiped on fail-stop; log and exit non-zero.
            eprintln!("[ms-sgm] FAIL-STOP: {e}");
            std::process::exit(1);
        }
    }

    engine.shutdown();
    eprintln!("[ms-sgm] shutdown complete");
}
