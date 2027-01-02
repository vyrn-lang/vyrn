//! The code between the module's functions and the host. The module's registers for
//! arguments are C's, behind the instance, so little moves.

use super::asm::{Asm, LINK, SP};
use crate::func::Code;
use crate::homes::is_float;
use crate::target::{Abi, Alu, Cond, First, Lane, Mem, Narrow, Reg, Shift, Size, Target, Xmm};
use wasmparser::{FuncType, ValType};

const INSTANCE: Reg = Asm::INSTANCE;
const MEMORY: Reg = Asm::MEMORY;
const FIRST: Reg = Reg(0);

fn code(a: Asm) -> Code {
    let (bytes, relocs) = a.finish().expect("every jump reaches");
    Code {
        bytes,
        relocs,
        frame: Vec::new(),
    }
}

/// The whole arguments of `ty`, and how many of them are on the stack.
fn arguments(ty: &FuncType) -> Result<(Vec<ValType>, usize), String> {
    let (floats, ints): (Vec<ValType>, Vec<ValType>) =
        ty.params().iter().partition(|t| is_float(**t));
    if floats.len() > 8 || ty.results().len() > 1 {
        return Err("a function of the host with many arguments or results".into());
    }
    let on_stack = ints.len().saturating_sub(Asm::ARGS.len());
    Ok((ints, on_stack))
}

/// See [`Target::to_c`].
pub fn to_c(ty: &FuncType, symbol: u32, first: First, abi: Abi) -> Result<Code, String> {
    let (ints, on_stack) = arguments(ty)?;
    let mut a = Asm::new();
    // C keeps only the low half of these, and a function of the module all of each.
    const KEPT: [(u8, u8); 4] = [(8, 9), (10, 11), (12, 13), (14, 15)];
    let floats = (8 * on_stack as i32 + 15) & -16;
    let link = floats + 128;
    let size = link + 16;
    a.add_imm(Size::B8, SP, SP, -size);
    a.store(Size::B8, Mem::at(SP, link), LINK);
    for ((x, y), at) in KEPT.iter().zip((floats..).step_by(32)) {
        a.pair(false, true, *x, *y, SP, at);
    }
    let mut to = 0;
    for (t, from) in ints[ints.len() - on_stack..]
        .iter()
        .zip((size..).step_by(8))
    {
        let (room, bytes) = match (abi, t) {
            (Abi::Apple, ValType::I32) if first == First::Instance => (Size::B4, 4),
            _ => (Size::B8, 8),
        };
        to = (to + bytes - 1) & -bytes;
        a.load(
            if *t == ValType::I32 { Size::B4 } else { room },
            FIRST,
            Mem::at(SP, from),
        );
        a.store(room, Mem::at(SP, to), FIRST);
        to += bytes;
    }
    if first == First::Memory {
        for (t, r) in ints.iter().zip(Asm::ARGS) {
            if *t == ValType::I32 {
                a.mov(Size::B4, *r, *r);
            }
        }
    }
    a.mov(Size::B8, FIRST, first.register(INSTANCE, MEMORY));
    a.call(symbol);
    for ((x, y), at) in KEPT.iter().zip((floats..).step_by(32)) {
        a.pair(true, true, *x, *y, SP, at);
    }
    // C leaves the upper half as it was.
    if ty.results() == [ValType::I32] {
        a.mov(Size::B4, FIRST, FIRST);
    }
    a.load(Size::B8, LINK, Mem::at(SP, link));
    a.add_imm(Size::B8, SP, SP, size);
    a.ret();
    Ok(code(a))
}

/// See [`Target::from_c`].
pub fn from_c(ty: &FuncType, symbol: u32) -> Result<Code, String> {
    let (ints, on_stack) = arguments(ty)?;
    if on_stack > 0 {
        return Err("an export with many arguments".into());
    }
    // What C keeps and a function of the module may change.
    const KEPT: [(u8, u8); 6] = [(19, 20), (21, 22), (23, 24), (25, 26), (27, 28), (29, 30)];
    let size = 16 * KEPT.len() as i32 + 64;
    let mut a = Asm::new();
    a.add_imm(Size::B8, SP, SP, -size);
    let around = |a: &mut Asm, load: bool| {
        for ((x, y), at) in KEPT.iter().zip((0..).step_by(16)) {
            a.pair(load, false, *x, *y, SP, at);
        }
        for (x, at) in (8..16).zip((size - 64..).step_by(8)) {
            let m = Mem::at(SP, at);
            if load {
                a.fload(crate::target::Float::F64, Xmm(x), m);
            } else {
                a.fstore(crate::target::Float::F64, m, Xmm(x));
            }
        }
    };
    around(&mut a, false);
    a.mov(Size::B8, INSTANCE, FIRST);
    a.load(Size::B8, MEMORY, Mem::at(INSTANCE, 0));
    for (t, r) in ints.iter().zip(Asm::ARGS) {
        if *t == ValType::I32 {
            a.mov(Size::B4, *r, *r);
        }
    }
    a.call(symbol);
    around(&mut a, true);
    a.add_imm(Size::B8, SP, SP, size);
    a.ret();
    Ok(code(a))
}

/// See [`Target::end`].
pub fn end(number: i64, symbol: u32) -> Code {
    let mut a = Asm::new();
    a.mov_imm(FIRST, number);
    a.call(symbol);
    a.stop();
    code(a)
}

const TO: Reg = Asm::ARGS[0];
const FROM: Reg = Asm::ARGS[1];
const COUNT: Reg = Asm::ARGS[2];
/// Where the two ranges end.
const TO_END: Reg = Reg(4);
const FROM_END: Reg = Reg(5);
const X: Reg = Reg(6);
const Y: Reg = Reg(7);

/// Copies `COUNT` bytes from `FROM` to `TO`, as if through a third place.
pub fn copy() -> Code {
    let mut a = Asm::new();
    let (small, four, one, up_to_32, back, none) = (
        a.label(),
        a.label(),
        a.label(),
        a.label(),
        a.label(),
        a.label(),
    );
    let add = |a: &mut Asm, to, x, y| a.compute(Alu::Add, Size::B8, to, x, y);
    add(&mut a, TO, MEMORY, TO);
    add(&mut a, FROM, MEMORY, FROM);
    add(&mut a, TO_END, TO, COUNT);
    add(&mut a, FROM_END, FROM, COUNT);
    a.compare_imm(Size::B8, COUNT, 16);
    a.jcc(Cond::B, small);
    a.compare_imm(Size::B8, COUNT, 32);
    a.jcc(Cond::Be, up_to_32);
    a.compute(Alu::Sub, Size::B8, X, TO, FROM);
    a.compare(Size::B8, X, COUNT);
    a.jcc(Cond::B, back);
    // Upwards, 32 bytes at a time, until at most 32 are left, which were read first, since
    // a write may cover them.
    a.pair(true, true, 0, 1, FROM_END, -32);
    a.add_imm(Size::B8, X, TO_END, -32);
    let up = a.label();
    a.bind(up);
    a.pair(true, true, 2, 3, FROM, 0);
    a.add_imm(Size::B8, FROM, FROM, 32);
    a.pair(false, true, 2, 3, TO, 0);
    a.add_imm(Size::B8, TO, TO, 32);
    a.compare(Size::B8, TO, X);
    a.jcc(Cond::B, up);
    a.pair(false, true, 0, 1, X, 0);
    a.ret();

    a.bind(back);
    // Downwards: the first 32 bytes are written last.
    a.pair(true, true, 0, 1, FROM, 0);
    a.add_imm(Size::B8, X, TO, 32);
    let down = a.label();
    a.bind(down);
    a.add_imm(Size::B8, FROM_END, FROM_END, -32);
    a.pair(true, true, 2, 3, FROM_END, 0);
    a.add_imm(Size::B8, TO_END, TO_END, -32);
    a.pair(false, true, 2, 3, TO_END, 0);
    a.compare(Size::B8, TO_END, X);
    a.jcc(Cond::A, down);
    a.pair(false, true, 0, 1, TO, 0);
    a.ret();

    a.bind(up_to_32);
    a.vload(Xmm(0), Mem::at(FROM, 0));
    a.vload(Xmm(1), Mem::at(FROM_END, -16));
    a.vstore(Mem::at(TO, 0), Xmm(0));
    a.vstore(Mem::at(TO_END, -16), Xmm(1));
    a.ret();

    a.bind(small);
    for (size, n, less) in [(Size::B8, 8, four), (Size::B4, 4, one)] {
        a.compare_imm(Size::B8, COUNT, n);
        a.jcc(Cond::B, less);
        a.load(size, X, Mem::at(FROM, 0));
        a.load(size, Y, Mem::at(FROM_END, -n));
        a.store(size, Mem::at(TO, 0), X);
        a.store(size, Mem::at(TO_END, -n), Y);
        a.ret();
        a.bind(less);
    }

    // 1 to 3 bytes: the first, the last, and the one in the middle.
    a.compare_imm(Size::B8, COUNT, 0);
    a.jcc(Cond::E, none);
    let middle = Reg(3);
    a.load_narrow(None, Narrow::B1, X, Mem::at(FROM, 0));
    a.load_narrow(None, Narrow::B1, Y, Mem::at(FROM_END, -1));
    a.shift_imm(Shift::Shr, Size::B8, middle, COUNT, 1);
    a.load_narrow(None, Narrow::B1, FROM, Mem::at(FROM, 0).plus(middle, 0));
    a.store_narrow(Narrow::B1, Mem::at(TO, 0), X);
    a.store_narrow(Narrow::B1, Mem::at(TO, 0).plus(middle, 0), FROM);
    a.store_narrow(Narrow::B1, Mem::at(TO_END, -1), Y);
    a.bind(none);
    a.ret();
    code(a)
}

/// Writes the low byte of the second argument to `COUNT` bytes from `TO` up.
pub fn fill() -> Code {
    let mut a = Asm::new();
    let (small, one, more, none) = (a.label(), a.label(), a.label(), a.label());
    let byte = FROM;
    a.compute(Alu::Add, Size::B8, TO, MEMORY, TO);
    a.compute(Alu::Add, Size::B8, TO_END, TO, COUNT);
    a.splat(Lane::B1, Xmm(0), byte);
    a.compare_imm(Size::B8, COUNT, 32);
    a.jcc(Cond::B, small);
    a.add_imm(Size::B8, X, TO_END, -32);
    let up = a.label();
    a.bind(up);
    a.pair(false, true, 0, 0, TO, 0);
    a.add_imm(Size::B8, TO, TO, 32);
    a.compare(Size::B8, TO, X);
    a.jcc(Cond::B, up);
    a.pair(false, true, 0, 0, X, 0);
    a.ret();

    a.bind(small);
    a.compare_imm(Size::B8, COUNT, 16);
    a.jcc(Cond::B, one);
    a.vstore(Mem::at(TO, 0), Xmm(0));
    a.vstore(Mem::at(TO_END, -16), Xmm(0));
    a.ret();

    a.bind(one);
    a.compare_imm(Size::B8, COUNT, 0);
    a.jcc(Cond::E, none);
    a.bind(more);
    a.store_narrow(Narrow::B1, Mem::at(TO, -1).plus(COUNT, 0), byte);
    a.add_imm(Size::B8, COUNT, COUNT, -1);
    a.compare_imm(Size::B8, COUNT, 0);
    a.jcc(Cond::Ne, more);
    a.bind(none);
    a.ret();
    code(a)
}
