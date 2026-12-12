pub mod adapters;
pub mod block;
pub mod ir;
pub mod planner;
pub mod validate;
pub mod wire;
pub mod writer;

pub use block::{pack_program, BlockConfig, EncodeError};
pub use ir::{Domain, Instr, Op, Program};
pub use planner::{plan, PlanConfig};
pub use writer::{write_msgm, write_msgm_file};

pub use adapters::types::{AdapterError, AdapterManifest, AdapterMode, AdapterOutput, EncodingInfo, InputLimits, LowerCtx};
