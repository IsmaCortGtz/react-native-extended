//! Sandboxed `wasmi` runtime enforcing ABI v1 isolation, resource limits, permissions, and
//! resumable host calls (`ADR-001`–`ADR-004`).

pub mod abi;
pub mod cache;
pub mod executor;
pub mod limits;
pub mod permissions;

use wasmi::{Config, Engine};

/// Canonical WebAssembly import module name for host functions (`docs/spec/abi.md`).
pub const HOST_IMPORT_MODULE: &str = "rnx_host";

const DEFAULT_MAX_RECURSION_DEPTH: usize = 256;

/// Creates a hardened `wasmi::Engine` configured with fuel metering and wasm32-only single memory.
#[must_use]
pub fn create_engine() -> Engine {
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .wasm_multi_memory(false)
        .set_max_recursion_depth(DEFAULT_MAX_RECURSION_DEPTH);
    Engine::new(&config)
}
