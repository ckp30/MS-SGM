//! Layer 4 (Silent OT / Ferret) pipeline integration.
//!
//! Spec: "Menggantikan pertukaran kunci berulang dengan satu benih acak (seed)
//! di awal sesi yang diekspansi secara lokal di dalam L2 Cache CPU, menekan
//! penggunaan bandwidth jaringan hingga ~15x lipat."
//!
//! This module owns the host-side OT session lifecycle:
//! - generate a 32-byte session seed (ALICE) / receive it (BOB)
//! - exchange the seed over the transport (one-time, small message)
//! - pass seed + mode to the C++ EMP bridge so Ferret/SilentOT is used
//! - keep the seed zeroized after use

use crate::transport::{ZeroCopyTransport, TransportHandle};
use std::io;
use zeroize::{Zeroize, ZeroizeOnDrop};

pub const OT_SEED_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OtMode {
    /// Silent OT / Ferret (preferred): local expansion from one seed.
    SilentFerret,
    /// IKNP-style OT extension fallback (higher bandwidth).
    IknpFallback,
}

impl OtMode {
    pub fn as_env(&self) -> &'static str {
        match self {
            OtMode::SilentFerret => "silent_ferret",
            OtMode::IknpFallback => "iknp",
        }
    }
}

#[derive(Clone, Zeroize, ZeroizeOnDrop)]
pub struct OtSeed {
    bytes: [u8; OT_SEED_LEN],
}

impl OtSeed {
    pub fn generate() -> io::Result<Self> {
        // Read from OS entropy source.
        let mut bytes = [0u8; OT_SEED_LEN];
        let mut f = std::fs::File::open("/dev/urandom")?;
        use std::io::Read;
        f.read_exact(&mut bytes)?;
        Ok(Self { bytes })
    }

    pub fn from_bytes(bytes: [u8; OT_SEED_LEN]) -> Self {
        Self { bytes }
    }

    pub fn as_bytes(&self) -> &[u8; OT_SEED_LEN] {
        &self.bytes
    }
}

impl core::fmt::Debug for OtSeed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // Never print seed material.
        f.write_str("OtSeed([REDACTED])")
    }
}

#[derive(Debug, Clone)]
pub struct SilentOtConfig {
    pub mode: OtMode,
    /// Number of OTs to pre-expand in offline phase (hint for bridge).
    pub preexpand_ots: usize,
}

impl Default for SilentOtConfig {
    fn default() -> Self {
        Self {
            mode: OtMode::SilentFerret,
            preexpand_ots: 1_000_000,
        }
    }
}

#[derive(Debug)]
pub struct SilentOtSession {
    pub config: SilentOtConfig,
    pub seed: OtSeed,
    pub role_party: i32, // 1=ALICE, 2=BOB
}

impl SilentOtSession {
    /// ALICE generates the seed; BOB receives it. The exchange is one-time.
    pub fn establish(
        role_party: i32,
        config: SilentOtConfig,
        transport: &mut TransportHandle,
    ) -> io::Result<Self> {
        let seed = if role_party == 1 {
            let seed = OtSeed::generate()?;
            transport.send_frame(seed.as_bytes())?;
            seed
        } else {
            let mut buf = [0u8; OT_SEED_LEN];
            let n = transport.recv_frame(&mut buf)?;
            if n != OT_SEED_LEN {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("expected {}-byte OT seed, got {}", OT_SEED_LEN, n),
                ));
            }
            OtSeed::from_bytes(buf)
        };
        Ok(Self {
            config,
            seed,
            role_party,
        })
    }

    /// Local expansion hook: in the full implementation this expands the seed
    /// into OT correlations in CPU cache (L2). The EMP Ferret backend performs
    /// the real expansion; this hook records the session parameters and keeps
    /// the seed available for the bridge.
    pub fn expansion_hint(&self) -> (OtMode, usize) {
        (self.config.mode, self.config.preexpand_ots)
    }
    /// Derive a deterministic 64-bit SS MAC delta from the exchanged OT seed.
    /// This makes the seed "real" in the host pipeline (session-bound semantic MAC).
    /// Real EMP Ferret uses the seed for OT correlation expansion; this derives a
    /// session binding key for the bytecode semantic layer.
    pub fn derive_mac_delta(&self) -> u64 {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"MS-SGM-v1/mac-delta");
        hasher.update(self.seed.as_bytes());
        let out = hasher.finalize();
        let mut b = [0u8; 8];
        b.copy_from_slice(&out[0..8]);
        let mut v = u64::from_le_bytes(b);
        let p = (1u64 << 61) - 1;
        v = (v % (p - 1)) + 1;
        v
    }

    /// Fingerprint for logs (no secret material).
    pub fn seed_fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"MS-SGM-v1/fp");
        hasher.update(self.seed.as_bytes());
        let out = hasher.finalize();
        format!("{:02x}{:02x}{:02x}{:02x}", out[0], out[1], out[2], out[3])
    }
}
