//! x86-64 machine code for native programs, without an assembler or a linker.
//!
//! [`asm`] encodes instructions. It knows no Vyrn: the generator that reads the
//! core chooses the instructions and the registers.

pub mod asm;
