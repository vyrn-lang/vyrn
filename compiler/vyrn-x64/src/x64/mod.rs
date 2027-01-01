//! x86-64: the encoder, and what the generator asks of this processor alone.

pub mod asm;
mod lower;
pub mod packed;
mod runtime;
mod vector;

use crate::func::{Stack, Step};
use crate::target::{Alu, Cond, Mem, Reg, Size, Target, Xmm};
use asm::Asm;

const ROOM: Reg = Reg::R11;
const FLOAT_ROOM: Xmm = Xmm(7);

/// What one access of a stack may skip: behind a stack lies one closed page.
const STACK_PAGE: i32 = 4096;

/// Starts a function: keeps `pushed` and makes `room`. A larger room is touched page by
/// page first, so that a stack that ends faults, and Windows gives it its next page.
pub(super) fn enter(a: &mut Asm, pushed: &[Reg], room: i32) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut step = |a: &Asm, what| {
        let end = a.code().len() as u32;
        steps.push(Step { end, what });
    };
    for r in pushed {
        a.push(*r);
        step(a, Stack::Push(*r));
    }
    if room >= STACK_PAGE {
        let all = room / STACK_PAGE * STACK_PAGE;
        let next = a.label();
        a.mov_imm(ROOM, 0);
        a.bind(next);
        a.alu_imm(Alu::Sub, Size::B8, ROOM, STACK_PAGE);
        let page = Mem::at(Reg::Rsp, 0).plus(ROOM, 0);
        a.alu_mem_imm(Alu::Cmp, Size::B4, page, 0);
        a.alu_imm(Alu::Cmp, Size::B8, ROOM, -all);
        a.jcc(Cond::Ne, next);
    }
    if room > 0 {
        a.alu_imm(Alu::Sub, Size::B8, Reg::Rsp, room);
        step(a, Stack::Room(room));
    }
    steps
}
