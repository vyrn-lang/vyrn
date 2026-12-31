//! x86-64 machine code for native programs, without a compiler of C.
//!
//! [`object`] turns a finished module into an object file that takes the place of the
//! C that `wasm2c` writes: the host calls the same functions. [`func`] chooses the
//! instructions of one function and [`homes`] the registers of its locals; [`asm`]
//! encodes them.

pub mod asm;
mod divide;
mod elf;
mod func;
mod homes;
mod inline;
mod module;
pub mod object;
mod once;
pub mod packed;
mod pe;
pub mod program;
mod runtime;
mod tidy;
mod vector;

/// The C the object of a module links with: it reserves the memory and grows it.
pub const MEMORY_C: &str = include_str!("memory.c");

/// Whether a program of this machine can hold what the generator writes.
pub const HERE: bool = cfg!(all(
    any(target_os = "linux", target_os = "windows"),
    target_arch = "x86_64"
));
