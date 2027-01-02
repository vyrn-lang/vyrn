//! What differs between processors.
//!
//! [`crate::func`] walks a function once for every processor. A [`Target`] names the
//! registers it may use, encodes the instructions it asks for, and writes the few
//! operations that need another sequence on each: divisions, shifts, conversions between
//! floats and whole numbers, and vectors.

use crate::func::{Code, Gen, Helper, Step, Test};
use wasmparser::{FuncType, Operator, ValType};

/// A general register, by its number in the encoding.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct Reg(pub u8);

/// A vector register, by its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
pub struct Xmm(pub u8);

/// The width of an integer operation. Writing 32 bits clears the upper half.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    B4,
    B8,
}

/// A load that fills a register from fewer bytes, or a store of fewer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Narrow {
    B1,
    B2,
    B4,
}

/// The width of a float operation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Float {
    F32,
    F64,
}

/// The width of a whole number in a vector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    B1,
    B2,
    B4,
    B8,
}

/// `[base + index * 2^shift + disp]`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mem {
    pub base: Reg,
    pub index: Option<(Reg, u8)>,
    pub disp: i32,
}

impl Mem {
    pub fn at(base: Reg, disp: i32) -> Mem {
        Mem {
            base,
            index: None,
            disp,
        }
    }

    /// Adds `index * 2^shift`.
    pub fn plus(self, index: Reg, shift: u8) -> Mem {
        assert!(shift < 4, "no index shifted by {shift}");
        Mem {
            index: Some((index, shift)),
            ..self
        }
    }
}

/// The two-operand integer operations that share one encoding.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Alu {
    Add = 0,
    Or = 1,
    And = 4,
    Sub = 5,
    Xor = 6,
    Cmp = 7,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Shift {
    Rol = 0,
    Ror = 1,
    Shl = 4,
    Shr = 5,
    Sar = 7,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum FloatOp {
    Sqrt = 0x51,
    Add = 0x58,
    Mul = 0x59,
    Sub = 0x5C,
    Min = 0x5D,
    Div = 0x5E,
    Max = 0x5F,
}

/// The rounding of `roundsd`, with the inexact exception off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Round {
    Nearest = 8,
    Down = 9,
    Up = 10,
    Zero = 11,
}

/// A condition of the flags, by its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Cond {
    O,
    No,
    B,
    Ae,
    E,
    Ne,
    Be,
    A,
    S,
    Ns,
    P,
    Np,
    L,
    Ge,
    Le,
    G,
}

impl Cond {
    pub const ALL: [Cond; 16] = [
        Cond::O,
        Cond::No,
        Cond::B,
        Cond::Ae,
        Cond::E,
        Cond::Ne,
        Cond::Be,
        Cond::A,
        Cond::S,
        Cond::Ns,
        Cond::P,
        Cond::Np,
        Cond::L,
        Cond::Ge,
        Cond::Le,
        Cond::G,
    ];

    /// The condition that holds where this one does not.
    pub fn inverse(self) -> Cond {
        Cond::ALL[self as usize ^ 1]
    }

    /// The condition after the two compared operands change places.
    pub fn swapped(self) -> Cond {
        match self {
            Cond::B => Cond::A,
            Cond::A => Cond::B,
            Cond::Ae => Cond::Be,
            Cond::Be => Cond::Ae,
            Cond::L => Cond::G,
            Cond::G => Cond::L,
            Cond::Ge => Cond::Le,
            Cond::Le => Cond::Ge,
            c => c,
        }
    }
}

/// A place in the code, with how many labels, jumps, symbols and cells of tables came
/// before it.
#[derive(Clone, Copy)]
pub struct Mark {
    pub at: u32,
    pub labels: usize,
    pub jumps: usize,
    pub relocs: usize,
    pub cells: usize,
}

/// A place in the code of one [`Asm`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Label(pub(crate) u32);

/// A 32-bit field that waits for the address of `symbol`, counted from the end of
/// the field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reloc {
    pub at: u32,
    pub symbol: u32,
}

/// A processor the generator writes code for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    X64,
    A64,
}

impl Arch {
    /// The processor of this machine, if the generator writes programs for the machine.
    pub const HERE: Option<Arch> = if cfg!(all(
        any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos"
        ),
        target_arch = "x86_64"
    )) {
        Some(Arch::X64)
    } else if cfg!(all(
        any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos"
        ),
        target_arch = "aarch64"
    )) {
        Some(Arch::A64)
    } else {
        None
    };
}

/// How C passes arguments, and what a C function keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Abi {
    /// Linux.
    SysV,
    Windows,
    /// macOS, where an argument on the stack takes no more room than it needs.
    Apple,
}

/// What a C function takes before the arguments of its call.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum First {
    /// The instance, for a function of the host.
    Instance,
    /// The module's memory, for a function of a library (`std/foreign`), which takes each whole
    /// argument as 64 bits.
    Memory,
}

impl First {
    /// The register that holds it, of the two.
    pub fn register(self, instance: Reg, memory: Reg) -> Reg {
        match self {
            First::Instance => instance,
            First::Memory => memory,
        }
    }
}

/// The registers of locals. A call may change the first `lost` of each kind, so only a
/// local that no call crosses lives there, or one used so much that it is saved around
/// each call. A function that uses one of the others saves it.
pub struct Locals {
    pub ints: &'static [Reg],
    pub floats: &'static [Xmm],
    /// How many whole registers, and how many vector registers, a call may change.
    pub lost: (usize, usize),
}

/// The part of a frame around a function's slots.
pub struct Frame<'a> {
    /// The registers the function saves.
    pub saved: &'a [Reg],
    pub kept: &'a [Xmm],
    /// Where the slots end, and the registers of `kept` start, 16 bytes each.
    pub above: i32,
    /// Whether the function calls another that comes back.
    pub calls: bool,
}

/// A processor, and the code of one function for it under construction. No method
/// changes the flags unless it says so.
pub trait Target: Default + Sized {
    const LOCALS: Locals;
    /// Where the arguments of a call are, the rest on the stack.
    const ARGS: &'static [Reg];
    /// Where the results of a call or a block are.
    const RESULTS: &'static [Reg];
    /// The first vector registers hold values between two instructions, and arguments.
    const FLOAT_TEMPS: u8;
    /// Free between two instructions.
    const ROOM: Reg;
    const FLOAT_ROOM: Xmm;
    /// The start of the module's memory, and its instance.
    const MEMORY: Reg;
    const INSTANCE: Reg;
    const STACK: Reg;
    /// What [`Target::compare_floats`] leaves for `a > b`, `a >= b`, `a == b` and `a != b`. A
    /// NaN answers all but the last with no.
    const FLOATS: [Test; 4];
    /// Fills the room between functions.
    const FILL: u8;
    /// The number of the processor in an ELF file, and the kind of a call to a symbol there
    /// with what it adds.
    const ELF: (u16, u64, i64);
    /// Whether one instruction multiplies and adds.
    const FUSED: bool;
    /// Whether one access takes an index and a distance.
    const BOTH: bool;
    /// What a loader maps at once.
    const PAGE: u64;

    /// The registers of values between two instructions, which a call may change, and the
    /// first of [`Locals::ints`] a local may take. `few` says that no call here and not the
    /// function itself takes more than three whole arguments.
    fn temps(few: bool) -> (&'static [Reg], usize);

    /// The bytes so far.
    fn code(&self) -> &[u8];

    /// The finished code and the places in it that wait for a symbol. Every label a jump
    /// names must be bound.
    ///
    /// # Errors
    ///
    /// A jump too far for the processor.
    fn finish(self) -> Result<(Vec<u8>, Vec<Reloc>), String>;

    /// Fills the field that `finish` named with the distance `by` from it to its symbol.
    /// Gives whether it reaches.
    fn patch(field: &mut [u8], by: i64) -> bool;

    // Moves.
    fn mov(&mut self, size: Size, to: Reg, from: Reg);
    fn mov_imm(&mut self, to: Reg, value: i64);
    fn load(&mut self, size: Size, to: Reg, from: Mem);
    fn store(&mut self, size: Size, to: Mem, from: Reg);
    /// Writes `value`, sign-extended to `size`.
    fn store_imm(&mut self, size: Size, to: Mem, value: i32);
    /// Fills `to` from fewer bytes: with the sign up to `size`, or with zeros.
    fn load_narrow(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Mem);
    /// As [`Target::load_narrow`], from the low bytes of a register.
    fn extend(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Reg);
    /// Writes the low bytes of `from`.
    fn store_narrow(&mut self, narrow: Narrow, to: Mem, from: Reg);
    /// Sets the whole of `to` to 1 or 0.
    fn set(&mut self, t: Test, to: Reg);
    /// `to = cond ? a : b`. `to` may be `a`, not `b`.
    fn choose(&mut self, cond: Cond, to: Reg, a: Reg, b: Reg);

    // Whole numbers. These change the flags.
    fn zero(&mut self, to: Reg);
    /// `to = a op b`. `to` may be `a`, and `b` too if the operands may change places.
    fn compute(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Reg);
    fn compute_imm(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: i32);
    fn compute_mem(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Mem);
    /// `to = a - b`.
    fn subtract_from(&mut self, size: Size, to: Reg, a: i32, b: Reg);
    fn multiply(&mut self, size: Size, to: Reg, a: Reg, b: Reg);
    fn multiply_imm(&mut self, size: Size, to: Reg, a: Reg, b: i32);
    /// `to = c + a * b`, or `c - a * b`. Only asked for if [`Target::FUSED`].
    fn multiply_add(&mut self, sub: bool, size: Size, to: Reg, a: Reg, b: Reg, c: Reg);
    /// `to = base + (index << by)`.
    fn scaled(&mut self, size: Size, to: Reg, base: Reg, index: Reg, by: u8);
    /// Leaves in the flags how `a` compares with `b`.
    fn compare(&mut self, size: Size, a: Reg, b: Reg);
    fn compare_imm(&mut self, size: Size, a: Reg, b: i32);
    fn compare_mem(&mut self, size: Size, a: Reg, b: Mem);

    // Floats.

    /// Copies the whole register.
    fn fmov(&mut self, to: Xmm, from: Xmm);
    fn fzero(&mut self, to: Xmm);
    fn fload(&mut self, float: Float, to: Xmm, from: Mem);
    fn fstore(&mut self, float: Float, to: Mem, from: Xmm);
    /// All 16 bytes, at any address.
    fn vload(&mut self, to: Xmm, from: Mem);
    fn vstore(&mut self, to: Mem, from: Xmm);
    /// `to = a op b`. `to` may be `a`, and `b` too if the operands may change places.
    fn float_compute(&mut self, op: FloatOp, float: Float, to: Xmm, a: Xmm, b: Xmm);
    fn sqrt(&mut self, float: Float, to: Xmm, from: Xmm);
    fn round(&mut self, mode: Round, float: Float, to: Xmm, from: Xmm);
    fn compare_floats(&mut self, float: Float, a: Xmm, b: Xmm);
    /// `from`, a float of the width `of`, as one of the other width.
    fn float_to_float(&mut self, of: Float, to: Xmm, from: Xmm);
    /// The bits of `from` in a vector register.
    fn int_to_bits(&mut self, size: Size, to: Xmm, from: Reg);
    fn bits_to_int(&mut self, size: Size, to: Reg, from: Xmm);
    fn int_to_lane(&mut self, lane: Lane, to: Xmm, from: Reg, k: u8);

    // Control.
    fn label(&mut self) -> Label;
    /// Puts `l` here.
    fn bind(&mut self, l: Label);
    /// This place. No jump to what comes next is taken out over it.
    fn mark(&mut self) -> Mark;
    /// Puts `code`, which has no label and no symbol, at `mark`: all that came after moves.
    fn insert(&mut self, mark: Mark, code: &[u8]);
    fn jmp(&mut self, to: Label);
    fn jcc(&mut self, cond: Cond, to: Label);
    /// Jumps to `to[index]`. `index` must be in range, and holds nothing after, as `room`.
    fn jump_table(&mut self, index: Reg, room: Reg, to: &[Label]);
    fn call(&mut self, symbol: u32);

    // Frames.

    /// The bytes of the frame, the saved registers it holds included.
    fn frame(f: &Frame) -> i32;
    /// Where the first argument on the stack is, for a function whose frame is `size`.
    fn first_argument(f: &Frame, size: i32) -> i32;
    /// Starts a function. A large frame is touched page by page first, so that a stack that
    /// ends faults, and Windows gives it its next page.
    fn enter(&mut self, f: &Frame, size: i32) -> Vec<Step>;
    /// Leaves the function.
    fn leave(&mut self, f: &Frame, size: i32);

    // Operations with a sequence of their own. Each takes its operands off the stack and
    // puts the result there.
    fn shift(g: &mut Gen<Self>, op: Shift, ty: ValType);
    fn divide(g: &mut Gen<Self>, ty: ValType, signed: bool, rest: bool);
    /// Counts the zeros before the first bit, or after the last if `last`.
    fn zeros(g: &mut Gen<Self>, ty: ValType, last: bool);
    fn ones(g: &mut Gen<Self>, ty: ValType);
    /// Changes the sign bit of a float, or clears it.
    fn sign(g: &mut Gen<Self>, ty: ValType, clear: bool);
    fn float_from_int(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool);
    /// A float cut to a whole number: the nearest one where it is out of range, and 0 for a
    /// NaN.
    fn cut(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool);
    /// # Errors
    ///
    /// The name of an instruction the generator does not take.
    fn vector(g: &mut Gen<Self>, op: &Operator) -> Result<(), String>;

    // The code between the module's functions and the host.

    /// Calls the C function `symbol` with `first` and then the arguments of `ty`.
    ///
    /// # Errors
    ///
    /// A type of function the generator does not take, as for [`Target::from_c`].
    fn to_c(ty: &FuncType, symbol: u32, first: First, abi: Abi) -> Result<Code, String>;
    /// The function `symbol` as C calls it, with the instance as the first argument.
    ///
    /// # Errors
    ///
    /// See [`Target::to_c`].
    fn from_c(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String>;
    /// The function `symbol` as `int f(instance, words)` of C, for a host that goes on after the
    /// code gave up: it takes each argument from its own word of 8 bytes, writes the result to the
    /// first, and gives 0. [`Target::give_up`] leaves it from anywhere below.
    ///
    /// # Errors
    ///
    /// See [`Target::to_c`].
    fn from_words(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String>;
    /// `f(instance)` of C, which ends the last [`Target::from_words`] of the instance with 1.
    fn give_up(abi: Abi) -> Code;
    /// Calls the C function `symbol`, which does not come back, with `number` and the instance.
    fn end(number: i64, symbol: u32, abi: Abi) -> Code;
    /// Copies or fills memory. The arguments are those of a function of the module, and only
    /// what a call may change changes.
    fn bytes(copy: bool) -> Code;
}

/// Writes the code of a helper.
pub fn helper<T: Target>(h: Helper, wide: bool, trap: u32, grow: u32, abi: Abi) -> Code {
    // The numbers of wasm-rt's traps.
    match h {
        Helper::Unreachable => T::end(5, trap, abi),
        Helper::DivideByZero => T::end(3, trap, abi),
        Helper::Overflow => T::end(2, trap, abi),
        Helper::Grow => {
            let address = if wide { ValType::I64 } else { ValType::I32 };
            T::to_c(
                &FuncType::new([address], [address]),
                grow,
                First::Instance,
                abi,
            )
            .expect("one argument and one result")
        }
        Helper::Copy => T::bytes(true),
        Helper::Fill => T::bytes(false),
    }
}
