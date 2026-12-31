//! x86-64 machine code for native programs, without a compiler of C.
//!
//! [`object`] turns a finished module into an object file that takes the place of the
//! C that `wasm2c` writes: the host calls the same functions. [`func`] chooses the
//! instructions of one function and [`homes`] the registers of its locals; [`asm`]
//! encodes them.

pub mod asm;
mod func;
mod homes;
mod module;
pub mod object;
pub mod packed;
mod runtime;
mod vector;
