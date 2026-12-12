//! FFI bridge to the C++ EMP (emp-ag2pc / emp-ot) crypto engine.
//!
//! The C API is defined in `cpp/include/ms_sgm_bridge.h` and implemented in
//! `cpp/src/ms_sgm_bridge.cpp`. When built with feature `stub-crypto` (or when
//! `emp-ffi` is disabled), the Rust side uses a local stub so the host crate
//! can be developed/tested without the EMP toolchain installed.

use core::ffi::{c_char, c_int, c_void};

/// Opaque handle owned by the C++ side.
pub type RawContext = *mut c_void;

#[cfg(feature = "emp-ffi")]
unsafe extern "C" {
    pub fn emp_init_malicious_context(party: c_int, port: c_int, ip: *const c_char) -> RawContext;

    /// Extended init with Layer-4 config (OT mode/seed + dispatch hints).
    /// `ot_mode`: "silent_ferret" or "iknp" (null = default).
    /// `ot_seed`: pointer to 32-byte seed (null = let bridge generate/use default).
    pub fn emp_init_malicious_context_ex(
        party: c_int,
        port: c_int,
        ip: *const c_char,
        ot_mode: *const c_char,
        ot_seed: *const u8,
        ot_seed_len: usize,
        dispatch: *const c_char,
        tee: *const c_char,
    ) -> RawContext;

    pub fn emp_stream_evaluate_block(
        ctx: RawContext,
        wire_buffer: *mut u8,
        buffer_len: usize,
        out_mac_valid: *mut bool,
    ) -> c_int;

    pub fn emp_destroy_context(ctx: RawContext);
}

// --- Stub backend (no EMP dependency) ---------------------------------------
// The stub models the control flow (init/evaluate/destroy) but performs no real
// cryptography. It is ONLY for local plumbing tests; it is NOT secure.

#[cfg(not(feature = "emp-ffi"))]
#[allow(non_snake_case)]
pub unsafe fn emp_init_malicious_context(
    _party: c_int,
    _port: c_int,
    _ip: *const c_char,
) -> RawContext {
    // Return a non-null sentinel so callers can distinguish "init ok" from null.
    std::ptr::NonNull::<u8>::dangling().as_ptr() as RawContext
}

#[cfg(not(feature = "emp-ffi"))]
#[allow(non_snake_case)]
pub unsafe fn emp_init_malicious_context_ex(
    party: c_int,
    port: c_int,
    ip: *const c_char,
    _ot_mode: *const c_char,
    _ot_seed: *const u8,
    _ot_seed_len: usize,
    _dispatch: *const c_char,
    _tee: *const c_char,
) -> RawContext {
    unsafe { emp_init_malicious_context(party, port, ip) }
}

#[cfg(not(feature = "emp-ffi"))]
#[allow(non_snake_case)]
pub unsafe fn emp_stream_evaluate_block(
    ctx: RawContext,
    wire_buffer: *mut u8,
    buffer_len: usize,
    out_mac_valid: *mut bool,
) -> c_int {
    if ctx.is_null() || wire_buffer.is_null() || out_mac_valid.is_null() {
        return -1;
    }
    if buffer_len < 64 {
        return -1;
    }
    // Stub: treat buffer as "valid MAC" and leave bytes untouched.
    unsafe { *out_mac_valid = true };
    0
}

#[cfg(not(feature = "emp-ffi"))]
#[allow(non_snake_case)]
pub unsafe fn emp_destroy_context(_ctx: RawContext) {
    // nothing to free for the dangling sentinel
}
