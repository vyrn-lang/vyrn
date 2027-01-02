//! The code between the module's functions and the host: calls of its imports, the
//! functions the host calls, and the helpers one instruction is too short for.

use super::asm::Asm;
use super::enter;
use crate::func::{size, Code, Stack, Step, LEFT};
use crate::homes::is_float;
use crate::target::{
    Abi, Alu, Cond, First, Lane, Mem, Narrow, Reg, Reloc, Shift, Size, Target, Xmm,
};
use wasmparser::{FuncType, ValType};

impl Abi {
    /// The registers of the first whole arguments.
    fn args(self) -> &'static [Reg] {
        match self {
            Abi::SysV | Abi::Apple => &[Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9],
            Abi::Windows => &[Reg::Rcx, Reg::Rdx, Reg::R8, Reg::R9],
        }
    }

    /// The bytes on the stack that a C function may use for its register arguments.
    fn shadow(self) -> i32 {
        match self {
            Abi::SysV | Abi::Apple => 0,
            Abi::Windows => 32,
        }
    }

    /// The registers C may change and a function of the module may not.
    fn lost(self) -> (&'static [Reg], std::ops::Range<u8>) {
        match self {
            Abi::SysV | Abi::Apple => (&[], 12..16),
            Abi::Windows => (&[], 0..0),
        }
    }

    /// The registers C keeps and a function of the module may change.
    fn kept(self) -> (&'static [Reg], std::ops::Range<u8>) {
        match self {
            Abi::SysV | Abi::Apple => (&[INSTANCE, MEMORY], 0..0),
            Abi::Windows => (&[INSTANCE, MEMORY, Reg::Rdi, Reg::Rsi], 6..12),
        }
    }
}

fn at(base: Reg, disp: i32) -> Mem {
    Mem::at(base, disp)
}

fn code(a: Asm, frame: Vec<Step>) -> Code {
    let (bytes, relocs): (Vec<u8>, Vec<Reloc>) = a.finish().expect("every jump reaches");
    Code {
        bytes,
        relocs,
        frame,
    }
}

/// `room` bytes, or the next number after which a call behind `pushed` registers finds
/// the stack at a multiple of 16.
fn aligned(room: i32, pushed: usize) -> i32 {
    room + (8 + 16 - (room + 8 * pushed as i32) % 16) % 16
}

/// See [`Target::to_c`].
pub fn to_c(ty: &FuncType, symbol: u32, first: First, abi: Abi) -> Result<Code, String> {
    let (lost, lost_floats) = abi.lost();
    let regs = abi.args();
    // Each argument: its type, which of the module's whole or other arguments it is, and its
    // place in C's. Windows counts the two together, and no other system does.
    let (mut ints, mut floats, mut on_stack) = (0, 0, 0);
    let mut args: Vec<(ValType, usize, Result<usize, i32>)> = Vec::new();
    for t in ty.params() {
        let (own, most) = match is_float(*t) {
            true => (&mut floats, 8),
            false => (&mut ints, regs.len()),
        };
        let k = *own;
        *own += 1;
        let place = match abi {
            Abi::Windows => args.len() + 1,
            _ if is_float(*t) => k,
            _ => k + 1,
        };
        let most = if abi == Abi::Windows {
            regs.len()
        } else {
            most
        };
        args.push((
            *t,
            k,
            if place < most {
                Ok(place)
            } else {
                Err(on_stack)
            },
        ));
        on_stack += i32::from(place >= most);
    }
    let kept = abi.shadow() + 8 * on_stack;
    let saved = lost_floats.len() as i32;
    let frame = aligned(kept + 16 * saved + 8 * lost.len() as i32, 0);
    let float = |k: usize| at(Reg::Rsp, kept + 16 * k as i32);
    let int = |k: usize| at(Reg::Rsp, kept + 16 * saved + 8 * k as i32);
    let mut a = Asm::new();
    let steps = enter(&mut a, &[], frame);
    // Those on the stack first, since the moves behind them take their registers.
    for (t, k, place) in &args {
        let Err(n) = place else { continue };
        let to = at(Reg::Rsp, abi.shadow() + 8 * n);
        if is_float(*t) {
            a.fstore(crate::target::Float::F64, to, Xmm(*k as u8));
            continue;
        }
        let r = match ARGS.get(*k) {
            Some(r) => *r,
            None => {
                let up = frame + 8 + 8 * (k - ARGS.len()) as i32;
                a.load(Size::B8, Reg::R11, at(Reg::Rsp, up));
                Reg::R11
            }
        };
        if first == First::Memory {
            a.mov(size(*t), r, r);
        }
        a.store(Size::B8, to, r);
    }
    for (k, x) in lost_floats.clone().enumerate() {
        a.vstore(float(k), Xmm(x));
    }
    for (k, r) in lost.iter().enumerate() {
        a.store(Size::B8, int(k), *r);
    }
    // From the last on: C's register for an argument is the module's for a later one.
    for (t, k, place) in args.iter().rev() {
        let Ok(place) = *place else { continue };
        if is_float(*t) {
            if place != *k {
                a.fmov(Xmm(place as u8), Xmm(*k as u8));
            }
        } else if regs[place] != ARGS[*k] || first == First::Memory {
            let whole = if first == First::Memory {
                size(*t)
            } else {
                Size::B8
            };
            a.mov(whole, regs[place], ARGS[*k]);
        }
    }
    a.mov(Size::B8, regs[0], first.register(INSTANCE, MEMORY));
    a.call(symbol);
    for (k, x) in lost_floats.enumerate() {
        a.vload(Xmm(x), float(k));
    }
    for (k, r) in lost.iter().enumerate() {
        a.load(Size::B8, *r, int(k));
    }
    match ty.results() {
        [] | [ValType::I64 | ValType::F32 | ValType::F64] => {}
        // C leaves the upper half as it was.
        [ValType::I32] => a.mov(Size::B4, Reg::Rax, Reg::Rax),
        _ => return Err("an import with several results".into()),
    }
    a.alu_imm(Alu::Add, Size::B8, Reg::Rsp, frame);
    a.ret();
    Ok(code(a, steps))
}

/// The function `symbol` as C calls it, with the instance as the first argument.
pub fn from_c(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String> {
    let ints = ty.params().iter().filter(|t| !is_float(**t));
    let regs = &abi.args()[1..];
    let few = ints.clone().count() <= regs.len();
    if !few || ty.results().len() > 1 {
        return Err("an export with many arguments or results".into());
    }
    if abi == Abi::Windows && ints.clone().count() != ty.params().len() {
        return Err("an export that takes a float".into());
    }
    let (kept, floats) = abi.kept();
    let room = aligned(16 * floats.len() as i32, kept.len());
    let float = |k: usize| at(Reg::Rsp, 16 * k as i32);
    let mut a = Asm::new();
    let steps = enter(&mut a, kept, room);
    for (k, x) in floats.clone().enumerate() {
        a.vstore(float(k), Xmm(x));
    }
    a.mov(Size::B8, INSTANCE, abi.args()[0]);
    a.load(Size::B8, MEMORY, at(INSTANCE, 0));
    // From the first on: the module's register for an argument is C's for an earlier one.
    for ((t, from), to) in ints.zip(regs).zip(ARGS.iter().copied()) {
        a.mov(size(*t), to, *from);
    }
    a.call(symbol);
    for (k, x) in floats.enumerate() {
        a.vload(Xmm(x), float(k));
    }
    if room > 0 {
        a.alu_imm(Alu::Add, Size::B8, Reg::Rsp, room);
    }
    for r in kept.iter().rev() {
        a.pop(*r);
    }
    a.ret();
    Ok(code(a, steps))
}

/// The registers C keeps, with those of [`Abi::kept`].
fn all_kept(abi: Abi) -> (&'static [Reg], std::ops::Range<u8>) {
    const ALL: &[Reg] = &[
        Reg::Rbx,
        Reg::Rbp,
        Reg::R12,
        Reg::R13,
        INSTANCE,
        MEMORY,
        Reg::Rdi,
        Reg::Rsi,
    ];
    match abi {
        Abi::SysV | Abi::Apple => (&ALL[..6], 0..0),
        Abi::Windows => (ALL, 6..16),
    }
}

/// See [`Target::from_words`].
pub fn from_words(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String> {
    const WORDS: Reg = Reg::Rbx;
    if ty.results().len() > 1 {
        return Err("an export with many results".into());
    }
    let (kept, floats) = all_kept(abi);
    let room = aligned(16 * floats.len() as i32, kept.len());
    let mut a = Asm::new();
    let mut steps = enter(&mut a, kept, room);
    for (k, x) in floats.enumerate() {
        a.vstore(at(Reg::Rsp, 16 * k as i32), Xmm(x));
    }
    a.mov(Size::B8, INSTANCE, abi.args()[0]);
    a.mov(Size::B8, WORDS, abi.args()[1]);
    a.load(Size::B8, MEMORY, at(INSTANCE, 0));
    a.store(Size::B8, at(INSTANCE, LEFT), Reg::Rsp);
    let ints = ty.params().iter().filter(|t| !is_float(**t)).count();
    let on_stack = (8 * ints.saturating_sub(ARGS.len()) as i32 + 15) & -16;
    if on_stack > 0 {
        a.alu_imm(Alu::Sub, Size::B8, Reg::Rsp, on_stack);
        steps.push(Step {
            end: a.code().len() as u32,
            what: Stack::Room(on_stack),
        });
    }
    // The last register for an argument also carries what goes on the stack, so that is first.
    let place = |k: usize| at(WORDS, 8 * k as i32);
    let whole = ty
        .params()
        .iter()
        .enumerate()
        .filter(|(_, t)| !is_float(**t));
    for (n, (k, t)) in whole.enumerate().collect::<Vec<_>>().into_iter().rev() {
        let to = ARGS.get(n).copied().unwrap_or(Reg::Rax);
        a.load(size(*t), to, place(k));
        if n >= ARGS.len() {
            a.store(Size::B8, at(Reg::Rsp, 8 * (n - ARGS.len()) as i32), to);
        }
    }
    let floats = ty
        .params()
        .iter()
        .enumerate()
        .filter(|(_, t)| is_float(**t));
    for (n, (k, _)) in floats.enumerate() {
        a.fload(crate::target::Float::F64, Xmm(n as u8), place(k));
    }
    a.call(symbol);
    match ty.results() {
        [t] if is_float(*t) => a.fstore(crate::target::Float::F64, place(0), Xmm(0)),
        [_] => a.store(Size::B8, place(0), Reg::Rax),
        _ => {}
    }
    if on_stack > 0 {
        a.alu_imm(Alu::Add, Size::B8, Reg::Rsp, on_stack);
    }
    a.zero(Reg::Rax);
    restore(&mut a, abi);
    Ok(code(a, steps))
}

/// Ends a function that [`from_words`] started.
fn restore(a: &mut Asm, abi: Abi) {
    let (kept, floats) = all_kept(abi);
    let room = aligned(16 * floats.len() as i32, kept.len());
    for (k, x) in floats.enumerate() {
        a.vload(Xmm(x), at(Reg::Rsp, 16 * k as i32));
    }
    a.alu_imm(Alu::Add, Size::B8, Reg::Rsp, room);
    for r in kept.iter().rev() {
        a.pop(*r);
    }
    a.ret();
}

/// See [`Target::give_up`].
pub fn give_up(abi: Abi) -> Code {
    let mut a = Asm::new();
    a.load(Size::B8, Reg::Rsp, at(abi.args()[0], LEFT));
    a.mov_imm(Reg::Rax, 1);
    restore(&mut a, abi);
    code(a, Vec::new())
}

/// Calls the C function `symbol`, which does not come back, with `number` and the instance.
pub fn end(number: i64, symbol: u32, abi: Abi) -> Code {
    let mut a = Asm::new();
    let steps = enter(&mut a, &[], aligned(abi.shadow(), 0));
    a.mov_imm(abi.args()[0], number);
    a.mov(Size::B8, abi.args()[1], INSTANCE);
    a.call(symbol);
    a.ud2();
    code(a, steps)
}

const ARGS: &[Reg] = Asm::ARGS;
const INSTANCE: Reg = Asm::INSTANCE;
const MEMORY: Reg = Asm::MEMORY;

const TO: Reg = Reg::Rsi;
const FROM: Reg = Reg::Rdx;
const COUNT: Reg = Reg::Rcx;
/// The count from which the string instructions win over a loop of 32 bytes.
const LARGE: i32 = 1024;

/// Copies `rcx` bytes from `rdx` to `rsi`, as if through a third place.
pub fn copy() -> Code {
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
    a.shift_imm(Shift::Shr, Size::B8, Reg::R9, 1);
    a.load_narrow(None, Narrow::B1, Reg::R11, at(FROM, 0).plus(Reg::R9, 0));
    a.store_narrow(Narrow::B1, at(TO, 0), Reg::Rax);
    a.store_narrow(Narrow::B1, at(TO, 0).plus(Reg::R9, 0), Reg::R11);
    a.store_narrow(Narrow::B1, end(TO, 1), Reg::R8);
    a.bind(none);
    a.ret();
    code(a, Vec::new())
}

/// Writes the low byte of `rdx` to `rcx` bytes from `rsi` up.
pub fn fill() -> Code {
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
    code(a, Vec::new())
}
