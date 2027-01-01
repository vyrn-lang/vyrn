//! AArch64: the encoder, and what the generator asks of this processor alone.

pub mod asm;
mod lower;
pub mod neon;
mod runtime;
mod vector;

use crate::target::{Reg, Xmm};

const ROOM: Reg = Reg(15);
const FLOAT_ROOM: Xmm = Xmm(16);
/// Free within one instruction, beside [`FLOAT_ROOM`].
const FLOAT_ROOMS: [Xmm; 2] = [Xmm(30), Xmm(31)];
