//! x86-64 and AArch64 machine code for native programs, without a compiler of C.
//!
//! [`program`] puts the code of a finished module behind a host that is an executable, and
//! that calls what the C of `wasm2c` would hold. [`func`] chooses the
//! instructions of one function and [`homes`] the registers of its locals. What differs
//! between the two processors is a [`target::Target`], in [`x64`] and [`a64`].

pub mod a64;
mod choose;
mod divide;
mod elf;
pub mod func;
mod homes;
mod inline;
mod lives;
mod lost;
mod macho;
mod module;
mod near;
mod once;
mod pe;
pub mod program;
mod reach;
mod sink;
pub mod target;
mod tidy;
pub mod x64;

/// `memory.c` for a program that clang compiled: what wabt's `wasm-rt-mem-impl.c` supplies, in
/// memory that never moves.
pub const WASM2C_MEMORY_C: &str = concat!("#define VYRN_WASM2C\n", include_str!("memory.c"));
