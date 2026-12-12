//! MS-SGM v1.0 host crate.
//!
//! This crate owns the memory-safe control plane (Layer 2) and orchestrates the
//! C++ authenticated-garbling engine (Layer 3) over a streaming, O(1)-memory
//! pipeline as specified in `blueprint-arsitektur-ms-sgm.md`.

pub mod bytecode;
pub mod engine;
pub mod ffi;
pub mod hal;
pub mod memory;
pub mod silent_ot;
pub mod transport;
pub mod io_map;
pub mod executor;

pub use bytecode::{build_block, build_block_into, BlockHeader, BlockReader};
pub use engine::{EngineConfig, EngineError, MaliciousEngine};
pub use hal::HardwareProfile;
pub use memory::{StreamingWireBuffer, WIRE_BUFFER_SIZE};
pub use silent_ot::{OtMode, SilentOtConfig, SilentOtSession};
pub use transport::{TransportConfig, TransportHandle, ZeroCopyTransport};
