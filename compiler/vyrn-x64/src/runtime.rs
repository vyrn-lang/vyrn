//! The code between the module's functions and the host: calls of its imports, the
//! functions the host calls, and the helpers one instruction is too short for.

use crate::asm::{Alu, Asm, Cond, Lane, Mem, Narrow, Reg, Reloc, Size, Xmm};
use crate::func::{Code, Helper, ARGS, INSTANCE, MEMORY};
use crate::homes::is_float;
use wasmparser::{FuncType, ValType};

/// The registers C may change and a function of the module may not.
const LOST: [Reg; 2] = [Reg::Rdi, Reg::R10];
const LOST_FLOATS: std::ops::Range<u8> = 8..16;

fn at(base: Reg, disp: i32) -> Mem {
    Mem::at(base, disp)
}

fn code(a: Asm) -> Code {
    let (bytes, relocs): (Vec<u8>, Vec<Reloc>) = a.finish();
    Code { bytes, relocs }
}

/// Calls the C function `symbol` with the word at `first` of the instance, or the
/// instance itself, and then the arguments of `ty`.
pub fn to_c(ty: &FuncType, symbol: u32, first: Option<i32>) -> Result<Code, String> {
    let ints = ty.params().iter().filter(|t| !is_float(**t)).count();
    // C passes one fewer of the module's arguments in registers.
    let in_regs = ARGS.len() - 1;
    let on_stack = ints.saturating_sub(in_regs) as i32;
    let floats = LOST_FLOATS.len() as i32;
    let kept = 8 * on_stack;
    let mut frame = kept + 16 * floats + 8 * LOST.len() as i32;
    if frame % 16 != 8 {
        frame += 8;
    }
    let mut a = Asm::new();
    a.alu_imm(Alu::Sub, Size::B8, Reg::Rsp, frame);
    for k in 0..on_stack {
        let r = if k == 0 {
            ARGS[in_regs]
        } else {
            a.load(Size::B8, Reg::R11, at(Reg::Rsp, frame + 8 * k));
            Reg::R11
        };
        a.store(Size::B8, at(Reg::Rsp, 8 * k), r);
    }
    for (k, x) in LOST_FLOATS.enumerate() {
        a.vstore(at(Reg::Rsp, kept + 16 * k as i32), Xmm(x));
    }
    for (k, r) in LOST.iter().enumerate() {
        a.store(
            Size::B8,
            at(Reg::Rsp, kept + 16 * floats + 8 * k as i32),
            *r,
        );
    }
    match first {
        Some(word) => a.load(Size::B8, Reg::Rdi, at(INSTANCE, word)),
        None => a.mov(Size::B8, Reg::Rdi, INSTANCE),
    }
    a.call(symbol);
    for (k, x) in LOST_FLOATS.enumerate() {
        a.vload(Xmm(x), at(Reg::Rsp, kept + 16 * k as i32));
    }
    for (k, r) in LOST.iter().enumerate() {
        a.load(
            Size::B8,
            *r,
            at(Reg::Rsp, kept + 16 * floats + 8 * k as i32),
        );
    }
    match ty.results() {
        [] | [ValType::I64 | ValType::F32 | ValType::F64] => {}
        // C leaves the upper half as it was.
        [ValType::I32] => a.mov(Size::B4, Reg::Rax, Reg::Rax),
        _ => return Err("an import with several results".into()),
    }
    a.alu_imm(Alu::Add, Size::B8, Reg::Rsp, frame);
    a.ret();
    Ok(code(a))
}

/// The function `symbol` as C calls it, with the instance as the first argument.
pub fn from_c(ty: &FuncType, symbol: u32) -> Result<Code, String> {
    let ints = ty.params().iter().filter(|t| !is_float(**t));
    if ints.clone().count() >= ARGS.len() || ty.results().len() > 1 {
        return Err("an export with many arguments or results".into());
    }
    let mut a = Asm::new();
    let saved = [
        Reg::Rbx,
        Reg::Rbp,
        Reg::R12,
        Reg::R13,
        INSTANCE,
        MEMORY,
        Reg::Rdi,
    ];
    for r in saved {
        a.push(r);
    }
    a.mov(Size::B8, INSTANCE, Reg::Rdi);
    a.load(Size::B8, MEMORY, at(INSTANCE, 0));
    for (t, r) in ints.zip(ARGS) {
        if *t == ValType::I32 {
            a.mov(Size::B4, r, r);
        }
    }
    a.call(symbol);
    for r in saved.into_iter().rev() {
        a.pop(r);
    }
    a.ret();
    Ok(code(a))
}

/// Ends the program with wasm-rt's trap `number`, which `symbol` takes.
pub fn trap(number: i64, symbol: u32) -> Code {
    let mut a = Asm::new();
    a.push(Reg::Rax);
    a.mov_imm(Reg::Rdi, number);
    a.call(symbol);
    a.ud2();
    code(a)
}

/// Ends the program with the text at `place`, for a function this machine has not.
/// `symbol` takes the place.
pub fn missing(place: u32, symbol: u32) -> Code {
    let mut a = Asm::new();
    a.push(Reg::Rax);
    a.mov_imm(Reg::Rdi, i64::from(place));
    a.call(symbol);
    a.ud2();
    code(a)
}

/// Writes the code of a helper. Each takes its arguments as a function of the module
/// does and changes only what a call may.
pub fn helper(h: Helper, wide: bool, trap_symbol: u32, grow_symbol: u32) -> Code {
    let address = if wide { ValType::I64 } else { ValType::I32 };
    match h {
        Helper::Unreachable => trap(5, trap_symbol),
        Helper::DivideByZero => trap(3, trap_symbol),
        Helper::Overflow => trap(2, trap_symbol),
        Helper::Grow => to_c(&FuncType::new([address], [address]), grow_symbol, None)
            .expect("one argument and one result"),
        Helper::Copy => copy(),
        Helper::Fill => fill(),
    }
}

const TO: Reg = Reg::Rsi;
const FROM: Reg = Reg::Rdx;
const COUNT: Reg = Reg::Rcx;
/// The count from which the string instructions win over a loop of 32 bytes.
const LARGE: i32 = 1024;

/// Copies `rcx` bytes from `rdx` to `rsi`, as if through a third place.
fn copy() -> Code {
    let mut a = Asm::new();
    let end = |base: Reg, back: i32| at(base, -back).plus(COUNT, 0);
    let (x, y, z, w) = (Xmm(0), Xmm(1), Xmm(2), Xmm(3));
    let (small, four, one, up_to_32, back, large, none) = (
        a.label(),
        a.label(),
        a.label(),
        a.label(),
        a.label(),
        a.label(),
        a.label(),
    );
    a.alu(Alu::Add, Size::B8, TO, MEMORY);
    a.alu(Alu::Add, Size::B8, FROM, MEMORY);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 16);
    a.jcc(Cond::B, small);
    // The last bytes are read first, since a write may cover them.
    a.vload(x, end(FROM, 16));
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 32);
    a.jcc(Cond::Be, up_to_32);
    a.vload(y, end(FROM, 32));
    a.mov(Size::B8, Reg::Rax, TO);
    a.alu(Alu::Sub, Size::B8, Reg::Rax, FROM);
    a.alu(Alu::Cmp, Size::B8, Reg::Rax, COUNT);
    a.jcc(Cond::B, back);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, LARGE);
    a.jcc(Cond::A, large);
    // Upwards, 32 bytes at a time, until at most 32 are left.
    a.lea(Size::B8, Reg::R8, end(TO, 32));
    let up = a.label();
    a.bind(up);
    a.vload(z, at(FROM, 0));
    a.vload(w, at(FROM, 16));
    a.vstore(at(TO, 0), z);
    a.vstore(at(TO, 16), w);
    a.alu_imm(Alu::Add, Size::B8, FROM, 32);
    a.alu_imm(Alu::Add, Size::B8, TO, 32);
    a.alu(Alu::Cmp, Size::B8, TO, Reg::R8);
    a.jcc(Cond::B, up);
    a.vstore(at(Reg::R8, 0), y);
    a.vstore(at(Reg::R8, 16), x);
    a.ret();

    a.bind(back);
    // Downwards: the first 32 bytes are written last.
    a.vload(x, at(FROM, 0));
    a.vload(y, at(FROM, 16));
    let down = a.label();
    a.bind(down);
    a.vload(z, end(FROM, 16));
    a.vload(w, end(FROM, 32));
    a.vstore(end(TO, 16), z);
    a.vstore(end(TO, 32), w);
    a.alu_imm(Alu::Sub, Size::B8, COUNT, 32);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 32);
    a.jcc(Cond::A, down);
    a.vstore(at(TO, 0), x);
    a.vstore(at(TO, 16), y);
    a.ret();

    a.bind(large);
    a.mov(Size::B8, Reg::Rax, Reg::Rdi);
    a.mov(Size::B8, Reg::Rdi, TO);
    a.mov(Size::B8, Reg::Rsi, FROM);
    a.rep_movsb();
    a.mov(Size::B8, Reg::Rdi, Reg::Rax);
    a.ret();

    a.bind(up_to_32);
    a.vload(y, at(FROM, 0));
    a.vstore(at(TO, 0), y);
    a.vstore(end(TO, 16), x);
    a.ret();

    a.bind(small);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 8);
    a.jcc(Cond::B, four);
    a.load(Size::B8, Reg::Rax, at(FROM, 0));
    a.load(Size::B8, Reg::R8, end(FROM, 8));
    a.store(Size::B8, at(TO, 0), Reg::Rax);
    a.store(Size::B8, end(TO, 8), Reg::R8);
    a.ret();

    a.bind(four);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 4);
    a.jcc(Cond::B, one);
    a.load(Size::B4, Reg::Rax, at(FROM, 0));
    a.load(Size::B4, Reg::R8, end(FROM, 4));
    a.store(Size::B4, at(TO, 0), Reg::Rax);
    a.store(Size::B4, end(TO, 4), Reg::R8);
    a.ret();

    // 1 to 3 bytes: the first, the last, and the one in the middle.
    a.bind(one);
    a.test(Size::B8, COUNT, COUNT);
    a.jcc(Cond::E, none);
    a.load_narrow(None, Narrow::B1, Reg::Rax, at(FROM, 0));
    a.load_narrow(None, Narrow::B1, Reg::R8, end(FROM, 1));
    a.mov(Size::B8, Reg::R9, COUNT);
    a.shift_imm(crate::asm::Shift::Shr, Size::B8, Reg::R9, 1);
    a.load_narrow(None, Narrow::B1, Reg::R11, at(FROM, 0).plus(Reg::R9, 0));
    a.store_narrow(Narrow::B1, at(TO, 0), Reg::Rax);
    a.store_narrow(Narrow::B1, at(TO, 0).plus(Reg::R9, 0), Reg::R11);
    a.store_narrow(Narrow::B1, end(TO, 1), Reg::R8);
    a.bind(none);
    a.ret();
    code(a)
}

/// Writes the low byte of `rdx` to `rcx` bytes from `rsi` up.
fn fill() -> Code {
    let mut a = Asm::new();
    let (small, one, more, large, none) = (a.label(), a.label(), a.label(), a.label(), a.label());
    let byte = Reg::Rdx;
    let end = |back: i32| at(TO, -back).plus(COUNT, 0);
    a.alu(Alu::Add, Size::B8, TO, MEMORY);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, LARGE);
    a.jcc(Cond::A, large);
    // Eight copies of the byte.
    a.extend(None, Narrow::B1, byte, byte);
    a.mov_imm(Reg::Rax, 0x0101_0101_0101_0101);
    a.imul(Size::B8, byte, Reg::Rax);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 16);
    a.jcc(Cond::B, small);
    a.int_to_bits(Size::B8, Xmm(0), byte);
    a.int_to_lane(Lane::B8, Xmm(0), byte, 1);
    a.lea(Size::B8, Reg::R8, end(16));
    let up = a.label();
    a.bind(up);
    a.vstore(at(TO, 0), Xmm(0));
    a.alu_imm(Alu::Add, Size::B8, TO, 16);
    a.alu(Alu::Cmp, Size::B8, TO, Reg::R8);
    a.jcc(Cond::B, up);
    a.vstore(at(Reg::R8, 0), Xmm(0));
    a.ret();

    a.bind(small);
    a.alu_imm(Alu::Cmp, Size::B8, COUNT, 8);
    a.jcc(Cond::B, one);
    a.store(Size::B8, at(TO, 0), byte);
    a.store(Size::B8, end(8), byte);
    a.ret();

    a.bind(one);
    a.test(Size::B8, COUNT, COUNT);
    a.jcc(Cond::E, none);
    a.bind(more);
    a.store_narrow(Narrow::B1, end(1), byte);
    a.alu_imm(Alu::Sub, Size::B8, COUNT, 1);
    a.jcc(Cond::Ne, more);
    a.bind(none);
    a.ret();

    a.bind(large);
    a.mov(Size::B8, Reg::R8, Reg::Rdi);
    a.mov(Size::B8, Reg::Rdi, TO);
    a.mov(Size::B4, Reg::Rax, byte);
    a.rep_stosb();
    a.mov(Size::B8, Reg::Rdi, Reg::R8);
    a.ret();
    code(a)
}
