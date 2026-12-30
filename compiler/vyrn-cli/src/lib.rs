//! The `wasi_snapshot_preview1` host as a library target, so `main.rs` and a
//! second crate (`vyrn-frontend`'s tests, as a dev-dependency) run compiled
//! programs through one host.

pub mod clib;
pub mod debugger;
pub mod gpu;
pub mod lanes;
pub mod ops;
mod poll;
pub mod process;
mod sampler;
pub mod sockets;
mod tls;
pub mod wasmrun;
pub mod wire;
pub mod workers;
