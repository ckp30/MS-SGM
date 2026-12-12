//! Layer 3 orchestration (host side): stream blocks through the authenticated
//! crypto engine and enforce the fail-stop batch-MAC policy.
//!
//! Security property: on any MAC failure or engine error, the wire buffer is
//! wiped in place before the error is returned (no partial output release).

use crate::ffi;
use crate::hal::HardwareProfile;
use crate::memory::StreamingWireBuffer;
use crate::silent_ot::{OtMode, SilentOtSession};
use crate::transport::{TransportConfig, TransportHandle, ZeroCopyTransport};
use crate::bytecode;
use crate::executor;
use core::ffi::{c_char, c_int};
use std::ffi::CString;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to initialize malicious context (party={party}, port={port})")]
    Init { party: i32, port: i32 },
    #[error("engine rejected input (code={0})")]
    Engine(i32),
    #[error("batch MAC verification failed: fail-stop triggered")]
    MacInvalid,
    #[error("bytecode semantic execution failed: {0}")]
    Semantic(String),
    #[error("invalid IP string: {0}")]
    InvalidIp(String),
    #[error("transport error: {0}")]
    Transport(String),
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub party: i32,
    pub port: u16,
    pub peer_ip: String,
    pub ot_mode: OtMode,
    pub preexpand_ots: usize,
    pub transport: TransportConfig,
    /// Session-bound MAC delta for SS semantic execution (derived from OT seed when present).
    pub mac_delta: u64,
}

impl EngineConfig {
    pub fn new(party: i32, port: u16, peer_ip: impl Into<String>) -> Self {
        Self {
            party,
            port,
            peer_ip: peer_ip.into(),
            ot_mode: OtMode::SilentFerret,
            preexpand_ots: 1_000_000,
            transport: TransportConfig::default(),
            mac_delta: crate::executor::MAC_DELTA_DEFAULT,
        }
    }
}

pub struct MaliciousEngine {
    ctx: ffi::RawContext,
    pub profile: HardwareProfile,
    pub ot_mode: OtMode,
    pub mac_delta: u64,
}

impl MaliciousEngine {
    /// Initialize the malicious-secure context (performs offline OT prep on the C++ side).
    pub fn new(party: i32, port: u16, ip: &str) -> Result<Self, EngineError> {
        let cfg = EngineConfig::new(party, port, ip);
        Self::new_with_config(&cfg, None)
    }

    /// Initialize with explicit Layer 4 config (HAL + Silent OT).
    pub fn new_with_config(
        cfg: &EngineConfig,
        ot_session: Option<&SilentOtSession>,
    ) -> Result<Self, EngineError> {
        let profile = HardwareProfile::detect();
        let c_ip = CString::new(cfg.peer_ip.clone())
            .map_err(|_| EngineError::InvalidIp(cfg.peer_ip.clone()))?;
        let c_ot_mode = CString::new(cfg.ot_mode.as_env()).unwrap();
        let c_dispatch = CString::new(format!("{:?}", profile.dispatch)).unwrap();
        let c_tee = CString::new(format!("{:?}", profile.tee)).unwrap();

        let (seed_ptr, seed_len) = match ot_session {
            Some(s) => {
                // Export seed to vendored Fpre Ferret hook (env-based, process-local).
                // Ferret backend is opt-in via MS_SGM_USE_FERRET_OT=1 (experimental hook).
                let hex: String = s.seed.as_bytes().iter().map(|b| format!("{:02x}", b)).collect();
                unsafe {
                    std::env::set_var("MS_SGM_OT_SEED_HEX", &hex);
                }
                (s.seed.as_bytes().as_ptr(), s.seed.as_bytes().len())
            }
            None => (core::ptr::null(), 0usize),
        };

        let ctx = unsafe {
            ffi::emp_init_malicious_context_ex(
                cfg.party as c_int,
                cfg.port as c_int,
                c_ip.as_ptr() as *const c_char,
                c_ot_mode.as_ptr(),
                seed_ptr,
                seed_len,
                c_dispatch.as_ptr(),
                c_tee.as_ptr(),
            )
        };
        if ctx.is_null() {
            return Err(EngineError::Init {
                party: cfg.party,
                port: cfg.port as i32,
            });
        }
        let mac_delta = match ot_session {
            Some(s) => s.derive_mac_delta(),
            None => cfg.mac_delta,
        };
        Ok(Self {
            ctx,
            profile,
            ot_mode: cfg.ot_mode,
            mac_delta,
        })
    }

    /// Evaluate one 64 KB block through the authenticated garbling engine.
    ///
    /// On success, `out` contains the evaluated output (caller is responsible
    /// for releasing/using it only after this returns Ok).
    /// On any failure, the buffer is wiped before returning.
    pub fn evaluate_block(&mut self, buf: &mut StreamingWireBuffer) -> Result<(), EngineError> {
        // 1) Semantic SS/GC bytecode execution (real instruction semantics).
        //    Only for valid MSGM blocks; raw/non-MSGM buffers skip to bridge.
        let is_msgm = bytecode::BlockHeader::decode(buf.as_slice()).is_ok();
        if is_msgm {
            let delta = self.mac_delta;
            if let Err(e) = executor::execute_block(unsafe { &mut *(buf.as_mut_slice().as_mut_ptr() as *mut [u8; 65536]) }, delta) {
                buf.wipe_in_place();
                return Err(match e {
                    executor::ExecError::MacInvalid => EngineError::MacInvalid,
                    other => EngineError::Semantic(other.to_string()),
                });
            }
        }

        // 2) Authenticated circuit evaluation (EMP/ag2pc bridge).
        let mut mac_valid = false;
        let rc = unsafe {
            ffi::emp_stream_evaluate_block(
                self.ctx,
                buf.as_mut_slice().as_mut_ptr(),
                buf.len(),
                &mut mac_valid as *mut bool,
            )
        };

        if rc != 0 || !mac_valid {
            // Fail-stop: destroy sensitive material before surfacing the error.
            buf.wipe_in_place();
            return Err(if !mac_valid {
                EngineError::MacInvalid
            } else {
                EngineError::Engine(rc)
            });
        }

        Ok(())
    }

    /// Streaming pipeline: receive framed blocks over transport, evaluate in-place
    /// in the same 64KB buffer (O(1)), and forward output frames. This overlaps
    /// network receive/send with local CPU evaluation at the block granularity.
    pub fn stream_from_transport(
        &mut self,
        transport: &mut TransportHandle,
        buf: &mut StreamingWireBuffer,
        max_blocks: Option<u64>,
    ) -> Result<u64, EngineError> {
        let mut processed = 0u64;
        loop {
            if let Some(max) = max_blocks {
                if processed >= max {
                    break;
                }
            }
            let n = transport
                .recv_frame(buf.as_mut_slice())
                .map_err(|e| EngineError::Transport(e.to_string()))?;
            if n == 0 {
                break;
            }
            // Evaluate in place (buffer reused).
            self.evaluate_block(buf)?;
            // Send evaluated output frame back/forward (zero-copy from same buffer).
            transport
                .send_frame(&buf.as_slice()[..n])
                .map_err(|e| EngineError::Transport(e.to_string()))?;
            processed += 1;
        }
        Ok(processed)
    }

    /// Consume the engine and release the C++ context.
    pub fn shutdown(self) {
        // Drop handles cleanup.
        drop(self);
    }
}

impl Drop for MaliciousEngine {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            unsafe { ffi::emp_destroy_context(self.ctx) };
            self.ctx = core::ptr::null_mut();
        }
    }
}

// RawContext is an opaque pointer managed by the C++ side; we only move it
// across threads under external synchronization. Marking Send is conservative.
unsafe impl Send for MaliciousEngine {}
