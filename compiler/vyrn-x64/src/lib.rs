//! x86-64 and AArch64 machine code for native programs, without a compiler of C.
//!
//! [`object`] turns a finished module into an object file that takes the place of the
//! C that `wasm2c` writes: the host calls the same functions. [`func`] chooses the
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
pub mod object;
mod once;
mod pe;
pub mod program;
mod reach;
mod sink;
pub mod target;
mod tidy;
pub mod x64;

/// The C the object of a module links with: it reserves the memory and grows it.
pub const MEMORY_C: &str = include_str!("memory.c");
