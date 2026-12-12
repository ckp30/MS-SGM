//! Layer 2: Memory management & register safety.
//!
//! - Fixed 64 KiB ring buffer aligned to 64-byte cache lines (O(1) footprint).
//! - In-place wire recycling (caller reuses slots based on liveness analysis).
//! - Explicit zeroization with compiler barrier to prevent dead-store elimination.

use std::sync::atomic::{compiler_fence, Ordering};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Fixed buffer size: 64 KB, matches the streaming bytecode block size.
pub const WIRE_BUFFER_SIZE: usize = 64 * 1024;
/// Cache-line alignment required by the spec.
pub const CACHE_LINE_ALIGN: usize = 64;

#[repr(align(64))]
#[derive(Zeroize, ZeroizeOnDrop)]
pub struct StreamingWireBuffer {
    data: [u8; WIRE_BUFFER_SIZE],
}

impl StreamingWireBuffer {
    pub fn new() -> Self {
        Self {
            data: [0u8; WIRE_BUFFER_SIZE],
        }
    }

    /// Returns a mutable view for the crypto engine / FFI to fill.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        &mut self.data
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Explicit in-place wipe used on wire recycling and on fail-stop.
    ///
    /// `#[inline(never)]` + a SeqCst compiler fence make the zeroing observable
    /// to the compiler so it cannot be optimized away. The disassembly audit
    /// (acceptance criterion #2) must confirm the physical zeroing instruction.
    #[inline(never)]
    pub fn wipe_in_place(&mut self) {
        self.data.zeroize();
        compiler_fence(Ordering::SeqCst);
    }
}

impl Default for StreamingWireBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_64k_and_cache_aligned() {
        let buf = StreamingWireBuffer::new();
        assert_eq!(buf.len(), 65536);
        assert_eq!(core::mem::align_of::<StreamingWireBuffer>(), 64);
    }

    #[test]
    fn wipe_clears_contents() {
        let mut buf = StreamingWireBuffer::new();
        for (i, b) in buf.as_mut_slice().iter_mut().enumerate() {
            *b = (i & 0xff) as u8;
        }
        assert!(buf.as_slice().iter().any(|&b| b != 0));
        buf.wipe_in_place();
        assert!(buf.as_slice().iter().all(|&b| b == 0));
    }
}
