//! Layer 4 (HAL): hardware-agnostic capability detection and silicon dispatch.
//!
//! The crypto engine selects instruction paths at runtime/build time:
//! - x86_64: AES-NI / VAES-512 / PCLMULQDQ; TEE: Intel TDX / AMD SEV-SNP
//! - ARM64:  ARMv8 Crypto Extensions / NEON / PMULL; TEE: ARM CCA
//!
//! This module detects the active profile, selects a dispatch plan, and exposes
//! TEE attestation hooks so the transport/engine can bind secrets to a measured
//! environment.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeeKind {
    IntelTdx,
    AmdSevSnp,
    ArmCca,
    None,
}

impl TeeKind {
    pub fn is_active(self) -> bool {
        !matches!(self, TeeKind::None)
    }
}

/// Which crypto acceleration path the C++ bridge should prefer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoDispatch {
    /// x86_64: AES-NI + PCLMULQDQ (+ VAES/AVX512 when available).
    X86AesNiPclmul,
    X86Vaes512,
    /// ARM64: ARMv8 Crypto Extensions + PMULL + NEON.
    ArmCryptoNeon,
    /// Portable scalar fallback (not constant-time hardened; for dev only).
    ScalarFallback,
}

#[derive(Debug, Clone)]
pub struct HardwareProfile {
    pub arch: Arch,
    pub aes_accel: bool,
    pub carryless_mul: bool, // PCLMULQDQ / PMULL
    pub wide_simd: bool,     // VAES-512 / NEON/ASIMD
    pub sha_accel: bool,
    pub tee: TeeKind,
    pub dispatch: CryptoDispatch,
}

impl HardwareProfile {
    pub fn detect() -> Self {
        let arch = if cfg!(target_arch = "x86_64") {
            Arch::X86_64
        } else if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::Other
        };

        #[cfg(target_arch = "x86_64")]
        let (aes_accel, carryless_mul, wide_simd, sha_accel) = (
            std::is_x86_feature_detected!("aes"),
            std::is_x86_feature_detected!("pclmulqdq"),
            std::is_x86_feature_detected!("vaes") && std::is_x86_feature_detected!("avx512f"),
            std::is_x86_feature_detected!("sha"),
        );

        #[cfg(target_arch = "aarch64")]
        let (aes_accel, carryless_mul, wide_simd, sha_accel) = (
            std::arch::is_aarch64_feature_detected!("aes"),
            std::arch::is_aarch64_feature_detected!("pmull"),
            std::arch::is_aarch64_feature_detected!("neon"),
            std::arch::is_aarch64_feature_detected!("sha2"),
        );

        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        let (aes_accel, carryless_mul, wide_simd, sha_accel) = (false, false, false, false);

        let tee = detect_tee(arch);
        let dispatch = select_dispatch(arch, aes_accel, carryless_mul, wide_simd);

        Self {
            arch,
            aes_accel,
            carryless_mul,
            wide_simd,
            sha_accel,
            tee,
            dispatch,
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "arch={:?} aes_accel={} clmul={} wide_simd={} sha={} tee={:?} dispatch={:?}",
            self.arch,
            self.aes_accel,
            self.carryless_mul,
            self.wide_simd,
            self.sha_accel,
            self.tee,
            self.dispatch
        )
    }

    /// Environment variables consumed by the C++ bridge/HAL to select code paths.
    pub fn dispatch_env(&self) -> Vec<(&'static str, &'static str)> {
        let mut v = Vec::new();
        match self.dispatch {
            CryptoDispatch::X86AesNiPclmul => {
                v.push(("MS_SGM_DISPATCH", "x86_aesni_pclmul"));
            }
            CryptoDispatch::X86Vaes512 => {
                v.push(("MS_SGM_DISPATCH", "x86_vaes512"));
            }
            CryptoDispatch::ArmCryptoNeon => {
                v.push(("MS_SGM_DISPATCH", "arm_crypto_neon"));
            }
            CryptoDispatch::ScalarFallback => {
                v.push(("MS_SGM_DISPATCH", "scalar"));
            }
        }
        match self.tee {
            TeeKind::IntelTdx => v.push(("MS_SGM_TEE", "intel_tdx")),
            TeeKind::AmdSevSnp => v.push(("MS_SGM_TEE", "amd_sev_snp")),
            TeeKind::ArmCca => v.push(("MS_SGM_TEE", "arm_cca")),
            TeeKind::None => v.push(("MS_SGM_TEE", "none")),
        }
        v
    }
}

fn select_dispatch(arch: Arch, aes: bool, clmul: bool, wide: bool) -> CryptoDispatch {
    match arch {
        Arch::X86_64 if aes && clmul && wide => CryptoDispatch::X86Vaes512,
        Arch::X86_64 if aes && clmul => CryptoDispatch::X86AesNiPclmul,
        Arch::Aarch64 if aes && clmul => CryptoDispatch::ArmCryptoNeon,
        Arch::Aarch64 if wide => CryptoDispatch::ArmCryptoNeon,
        _ => CryptoDispatch::ScalarFallback,
    }
}

fn detect_tee(arch: Arch) -> TeeKind {
    // Linux-exposed TEE device/firmware indicators. These are presence checks;
    // real attestation requires platform-specific ioctl/ABI calls.
    match arch {
        Arch::X86_64 => {
            if Path::new("/dev/tdx_guest").exists() || Path::new("/dev/tdx-guest").exists() {
                return TeeKind::IntelTdx;
            }
            if Path::new("/dev/sev-guest").exists() || Path::new("/dev/sev").exists() {
                return TeeKind::AmdSevSnp;
            }
            // SEV-SNP/TDX may also be visible via sysfs.
            if sysfs_contains("/sys/firmware/tee", "tdx") {
                return TeeKind::IntelTdx;
            }
            if sysfs_contains("/sys/firmware/tee", "sev") {
                return TeeKind::AmdSevSnp;
            }
            // AMD SEV-SNP sometimes exposed in cpuinfo flags / kvm-amd.
            if cpuinfo_has_flag("sev_snp") || cpuinfo_has_flag("sev") {
                // Host capability != guest TEE; only treat as active when guest device exists.
                // Keep as None here to avoid false positives.
            }
            TeeKind::None
        }
        Arch::Aarch64 => {
            if Path::new("/dev/cca_guest").exists() || Path::new("/sys/firmware/arm_cca").exists() {
                return TeeKind::ArmCca;
            }
            TeeKind::None
        }
        Arch::Other => TeeKind::None,
    }
}

fn sysfs_contains(path: &str, needle: &str) -> bool {
    let p = Path::new(path);
    if !p.exists() {
        return false;
    }
    if let Ok(entries) = fs::read_dir(p) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.contains(needle) {
                return true;
            }
        }
    }
    false
}

fn cpuinfo_has_flag(flag: &str) -> bool {
    fs::read_to_string("/proc/cpuinfo")
        .map(|s| s.to_lowercase().contains(&flag.to_lowercase()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_does_not_panic() {
        let p = HardwareProfile::detect();
        let s = p.summary();
        assert!(s.contains("arch="));
        assert!(!p.dispatch_env().is_empty());
    }
}
