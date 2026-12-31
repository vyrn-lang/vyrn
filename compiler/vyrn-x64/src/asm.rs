//! The encoder: one method per form of instruction, writing into one buffer.
//!
//! Only what the baseline (x86-64-v2) has. A jump forward takes the 32-bit form,
//! since its distance is not known; a jump back takes the short form where it
//! reaches. `tests/encodings.rs` holds each form against LLVM's assembler.

use crate::packed::Packed;

/// A general register, by its number in the encoding.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Reg {
    Rax,
    Rcx,
    Rdx,
    Rbx,
    Rsp,
    Rbp,
    Rsi,
    Rdi,
    R8,
    R9,
    R10,
    R11,
    R12,
    R13,
    R14,
    R15,
}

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

    /// Adds `index * 2^shift`. The stack pointer cannot be an index.
    pub fn plus(self, index: Reg, shift: u8) -> Mem {
        assert!(
            index != Reg::Rsp && shift < 4,
            "no index {index:?} << {shift}"
        );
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

/// The one-operand operations on `rdx:rax`, and the two on a register alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Unary {
    Not = 2,
    Neg = 3,
    Mul = 4,
    Imul = 5,
    Div = 6,
    Idiv = 7,
}

/// Counts of bits: `popcnt`, and the two scans, whose answer for 0 is undefined.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bits {
    Popcnt,
    Bsf,
    Bsr,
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

/// A place in the code of one [`Asm`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Label(u32);

/// A 32-bit field that waits for the address of `symbol`, counted from the end of
/// the field.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Reloc {
    pub at: u32,
    pub symbol: u32,
}

const UNBOUND: u32 = u32::MAX;

/// The register or memory operand of an instruction.
#[derive(Clone, Copy)]
enum Rm {
    R(u8),
    M(Mem),
}

/// The code of one function under construction.
#[derive(Default)]
pub struct Asm {
    code: Vec<u8>,
    labels: Vec<u32>,
    /// Jumps to a label not bound yet: the end of the 32-bit field, and the label.
    jumps: Vec<(u32, Label)>,
    relocs: Vec<Reloc>,
    /// Cells of jump tables: where, the start of the table, and the label.
    cells: Vec<(u32, u32, Label)>,
    /// A register that an `and`, `or` or `xor` just wrote, and where the code was then: the
    /// flags are as `test` would leave them.
    tested: Option<(Reg, Size, u32)>,
}

impl Asm {
    pub fn new() -> Asm {
        Asm::default()
    }

    /// The bytes so far.
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    /// The finished code and the places in it that wait for a symbol. Every label
    /// a jump names must be bound.
    pub fn finish(mut self) -> (Vec<u8>, Vec<Reloc>) {
        for (end, l) in std::mem::take(&mut self.jumps) {
            let to = self.labels[l.0 as usize];
            assert!(to != UNBOUND, "a jump to a label with no place");
            self.patch(end, to);
        }
        for (at, start, l) in std::mem::take(&mut self.cells) {
            let to = self.labels[l.0 as usize];
            assert!(to != UNBOUND, "a table's label with no place");
            let at = at as usize;
            self.code[at..at + 4].copy_from_slice(&to.wrapping_sub(start).to_le_bytes());
        }
        (self.code, self.relocs)
    }

    fn here(&self) -> u32 {
        u32::try_from(self.code.len()).expect("a function of less than 4 GiB")
    }

    fn patch(&mut self, end: u32, to: u32) {
        let end = end as usize;
        self.code[end - 4..end].copy_from_slice(&(to.wrapping_sub(end as u32)).to_le_bytes());
    }

    // The form of an instruction: prefix, REX, opcode, operands.

    /// Writes one instruction with the operand fields `reg` and `rm`. `low` says that a
    /// byte register is named, so that numbers 4 to 7 need a REX prefix to mean
    /// `spl` to `dil`.
    fn op(&mut self, prefix: Option<u8>, wide: bool, opcode: &[u8], reg: u8, rm: Rm, low: bool) {
        self.code.extend(prefix);
        let (x, b) = match rm {
            Rm::R(r) => (0, r),
            Rm::M(m) => (m.index.map_or(0, |(i, _)| i as u8), m.base as u8),
        };
        let rex = 0x40 | (wide as u8) << 3 | (reg >> 3) << 2 | (x >> 3) << 1 | b >> 3;
        if rex != 0x40 || low {
            self.code.push(rex);
        }
        self.code.extend(opcode);
        self.operands(reg & 7, rm);
    }

    fn operands(&mut self, reg: u8, rm: Rm) {
        let m = match rm {
            Rm::R(r) => return self.code.push(0xC0 | reg << 3 | r & 7),
            Rm::M(m) => m,
        };
        let base = m.base as u8 & 7;
        // A base of `rbp` or `r13` with no displacement means another form.
        let mode = match m.disp {
            0 if base != 5 => 0,
            -128..=127 => 1,
            _ => 2,
        };
        match m.index {
            None if base != 4 => self.code.push(mode << 6 | reg << 3 | base),
            index => {
                let (i, shift) = index.map_or((4, 0), |(i, s)| (i as u8 & 7, s));
                self.code.push(mode << 6 | reg << 3 | 4);
                self.code.push(shift << 6 | i << 3 | base);
            }
        }
        match mode {
            0 => {}
            1 => self.code.push(m.disp as u8),
            _ => self.code.extend(m.disp.to_le_bytes()),
        }
    }

    fn int(&mut self, size: Size, opcode: &[u8], reg: u8, rm: Rm) {
        self.op(None, size == Size::B8, opcode, reg, rm, false);
    }

    // Moves.

    pub fn mov(&mut self, size: Size, to: Reg, from: Reg) {
        self.int(size, &[0x8B], to as u8, Rm::R(from as u8));
    }

    /// Sets `to` to `value` in the shortest form. It leaves the flags alone, so 0 is
    /// a move too.
    pub fn mov_imm(&mut self, to: Reg, value: i64) {
        let r = to as u8;
        if let Ok(v) = u32::try_from(value) {
            if r > 7 {
                self.code.push(0x41);
            }
            self.code.push(0xB8 | r & 7);
            self.code.extend(v.to_le_bytes());
        } else if let Ok(v) = i32::try_from(value) {
            self.int(Size::B8, &[0xC7], 0, Rm::R(r));
            self.code.extend(v.to_le_bytes());
        } else {
            self.code.extend([0x48 | r >> 3, 0xB8 | r & 7]);
            self.code.extend(value.to_le_bytes());
        }
    }

    pub fn load(&mut self, size: Size, to: Reg, from: Mem) {
        self.int(size, &[0x8B], to as u8, Rm::M(from));
    }

    pub fn store(&mut self, size: Size, to: Mem, from: Reg) {
        self.int(size, &[0x89], from as u8, Rm::M(to));
    }

    /// Writes `value`, sign-extended to `size`.
    pub fn store_imm(&mut self, size: Size, to: Mem, value: i32) {
        self.int(size, &[0xC7], 0, Rm::M(to));
        self.code.extend(value.to_le_bytes());
    }

    /// Fills `to` from fewer bytes: with the sign up to `size`, or with zeros.
    pub fn load_narrow(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Mem) {
        self.extend_rm(signed, narrow, to, Rm::M(from), false);
    }

    /// As [`Asm::load_narrow`], from the low bytes of a register.
    pub fn extend(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Reg) {
        let low = narrow == Narrow::B1 && from as u8 > 3;
        self.extend_rm(signed, narrow, to, Rm::R(from as u8), low);
    }

    fn extend_rm(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, rm: Rm, low: bool) {
        let wide = signed == Some(Size::B8);
        let opcode: &[u8] = match (narrow, signed.is_some()) {
            (Narrow::B1, true) => &[0x0F, 0xBE],
            (Narrow::B1, false) => &[0x0F, 0xB6],
            (Narrow::B2, true) => &[0x0F, 0xBF],
            (Narrow::B2, false) => &[0x0F, 0xB7],
            (Narrow::B4, true) if wide => &[0x63],
            (Narrow::B4, _) => &[0x8B],
        };
        self.op(None, wide, opcode, to as u8, rm, low);
    }

    /// Writes the low bytes of `from`.
    pub fn store_narrow(&mut self, narrow: Narrow, to: Mem, from: Reg) {
        let (prefix, opcode) = match narrow {
            Narrow::B1 => (None, 0x88),
            Narrow::B2 => (Some(0x66), 0x89),
            Narrow::B4 => (None, 0x89),
        };
        let low = narrow == Narrow::B1 && from as u8 > 3;
        self.op(prefix, false, &[opcode], from as u8, Rm::M(to), low);
    }

    pub fn lea(&mut self, size: Size, to: Reg, of: Mem) {
        self.int(size, &[0x8D], to as u8, Rm::M(of));
    }

    /// The address of `symbol`.
    pub fn lea_symbol(&mut self, to: Reg, symbol: u32) {
        let r = to as u8;
        self.code
            .extend([0x48 | (r >> 3) << 2, 0x8D, (r & 7) << 3 | 5]);
        self.symbol(symbol);
    }

    pub fn cmov(&mut self, cond: Cond, size: Size, to: Reg, from: Reg) {
        self.int(
            size,
            &[0x0F, 0x40 | cond as u8],
            to as u8,
            Rm::R(from as u8),
        );
    }

    /// Sets the whole of `to` to 1 or 0. It keeps the flags.
    pub fn set(&mut self, cond: Cond, to: Reg) {
        let low = to as u8 > 3;
        self.op(
            None,
            false,
            &[0x0F, 0x90 | cond as u8],
            0,
            Rm::R(to as u8),
            low,
        );
        self.extend(None, Narrow::B1, to, to);
    }

    pub fn push(&mut self, r: Reg) {
        if r as u8 > 7 {
            self.code.push(0x41);
        }
        self.code.push(0x50 | r as u8 & 7);
    }

    pub fn pop(&mut self, r: Reg) {
        if r as u8 > 7 {
            self.code.push(0x41);
        }
        self.code.push(0x58 | r as u8 & 7);
    }

    // Integers.

    pub fn alu(&mut self, op: Alu, size: Size, to: Reg, from: Reg) {
        self.int(size, &[(op as u8) << 3 | 3], to as u8, Rm::R(from as u8));
        self.logic(op, size, to);
    }

    fn logic(&mut self, op: Alu, size: Size, to: Reg) {
        if matches!(op, Alu::And | Alu::Or | Alu::Xor) {
            self.tested = Some((to, size, self.here()));
        }
    }

    /// Compares `r` with 0, unless the flags already say how it compares.
    pub fn test_zero(&mut self, size: Size, r: Reg) {
        if self.tested != Some((r, size, self.here())) {
            self.test(size, r, r);
        }
    }

    pub fn alu_mem(&mut self, op: Alu, size: Size, to: Reg, from: Mem) {
        self.int(size, &[(op as u8) << 3 | 3], to as u8, Rm::M(from));
    }

    pub fn alu_imm(&mut self, op: Alu, size: Size, to: Reg, value: i32) {
        self.alu_imm_rm(op, size, Rm::R(to as u8), value);
        self.logic(op, size, to);
    }

    pub fn alu_mem_imm(&mut self, op: Alu, size: Size, to: Mem, value: i32) {
        self.alu_imm_rm(op, size, Rm::M(to), value);
    }

    fn alu_imm_rm(&mut self, op: Alu, size: Size, rm: Rm, value: i32) {
        if let Ok(v) = i8::try_from(value) {
            self.int(size, &[0x83], op as u8, rm);
            self.code.push(v as u8);
        } else {
            self.int(size, &[0x81], op as u8, rm);
            self.code.extend(value.to_le_bytes());
        }
    }

    pub fn test(&mut self, size: Size, a: Reg, b: Reg) {
        self.int(size, &[0x85], b as u8, Rm::R(a as u8));
    }

    pub fn test_imm(&mut self, size: Size, a: Reg, value: i32) {
        self.int(size, &[0xF7], 0, Rm::R(a as u8));
        self.code.extend(value.to_le_bytes());
    }

    pub fn imul(&mut self, size: Size, to: Reg, from: Reg) {
        self.int(size, &[0x0F, 0xAF], to as u8, Rm::R(from as u8));
    }

    /// `to = from * value`.
    pub fn imul_imm(&mut self, size: Size, to: Reg, from: Reg, value: i32) {
        if let Ok(v) = i8::try_from(value) {
            self.int(size, &[0x6B], to as u8, Rm::R(from as u8));
            self.code.push(v as u8);
        } else {
            self.int(size, &[0x69], to as u8, Rm::R(from as u8));
            self.code.extend(value.to_le_bytes());
        }
    }

    pub fn unary(&mut self, op: Unary, size: Size, r: Reg) {
        self.int(size, &[0xF7], op as u8, Rm::R(r as u8));
    }

    /// Fills `rdx` with the sign of `rax`, before a signed division.
    pub fn sign_to_rdx(&mut self, size: Size) {
        if size == Size::B8 {
            self.code.push(0x48);
        }
        self.code.push(0x99);
    }

    pub fn shift_imm(&mut self, op: Shift, size: Size, r: Reg, by: u8) {
        assert!(
            by < if size == Size::B8 { 64 } else { 32 },
            "a shift by {by}"
        );
        self.int(size, &[0xC1], op as u8, Rm::R(r as u8));
        self.code.push(by);
    }

    /// Shifts by `cl`.
    pub fn shift_cl(&mut self, op: Shift, size: Size, r: Reg) {
        self.int(size, &[0xD3], op as u8, Rm::R(r as u8));
    }

    pub fn bits(&mut self, op: Bits, size: Size, to: Reg, from: Reg) {
        let (prefix, opcode) = match op {
            Bits::Popcnt => (Some(0xF3), 0xB8),
            Bits::Bsf => (None, 0xBC),
            Bits::Bsr => (None, 0xBD),
        };
        let wide = size == Size::B8;
        self.op(
            prefix,
            wide,
            &[0x0F, opcode],
            to as u8,
            Rm::R(from as u8),
            false,
        );
    }

    // Floats.

    fn sse(&mut self, float: Float, opcode: u8, reg: u8, rm: Rm) {
        let prefix = match float {
            Float::F32 => 0xF3,
            Float::F64 => 0xF2,
        };
        self.op(Some(prefix), false, &[0x0F, opcode], reg, rm, false);
    }

    /// Copies the whole register, which depends on no earlier value of `to`.
    pub fn movaps(&mut self, to: Xmm, from: Xmm) {
        self.op(None, false, &[0x0F, 0x28], to.0, Rm::R(from.0), false);
    }

    pub fn fload(&mut self, float: Float, to: Xmm, from: Mem) {
        self.sse(float, 0x10, to.0, Rm::M(from));
    }

    pub fn fstore(&mut self, float: Float, to: Mem, from: Xmm) {
        self.sse(float, 0x11, from.0, Rm::M(to));
    }

    /// All 16 bytes, at any address.
    pub fn vload(&mut self, to: Xmm, from: Mem) {
        self.op(None, false, &[0x0F, 0x10], to.0, Rm::M(from), false);
    }

    pub fn vstore(&mut self, to: Mem, from: Xmm) {
        self.op(None, false, &[0x0F, 0x11], from.0, Rm::M(to), false);
    }

    pub fn float(&mut self, op: FloatOp, float: Float, to: Xmm, from: Xmm) {
        self.sse(float, op as u8, to.0, Rm::R(from.0));
    }

    pub fn float_mem(&mut self, op: FloatOp, float: Float, to: Xmm, from: Mem) {
        self.sse(float, op as u8, to.0, Rm::M(from));
    }

    /// Compares; a NaN sets `P`, `B` and `E`.
    pub fn fcmp(&mut self, float: Float, a: Xmm, b: Xmm) {
        let prefix = (float == Float::F64).then_some(0x66);
        self.op(prefix, false, &[0x0F, 0x2E], a.0, Rm::R(b.0), false);
    }

    /// The bits of `from` in a vector register.
    pub fn int_to_bits(&mut self, size: Size, to: Xmm, from: Reg) {
        let wide = size == Size::B8;
        self.op(
            Some(0x66),
            wide,
            &[0x0F, 0x6E],
            to.0,
            Rm::R(from as u8),
            false,
        );
    }

    pub fn bits_to_int(&mut self, size: Size, to: Reg, from: Xmm) {
        let wide = size == Size::B8;
        self.op(
            Some(0x66),
            wide,
            &[0x0F, 0x7E],
            from.0,
            Rm::R(to as u8),
            false,
        );
    }

    /// `from`, a signed integer, as a float. The rest of `to` keeps its value, so clear
    /// it first where it was written long ago.
    pub fn int_to_float(&mut self, float: Float, size: Size, to: Xmm, from: Reg) {
        let prefix = if float == Float::F32 { 0xF3 } else { 0xF2 };
        let wide = size == Size::B8;
        self.op(
            Some(prefix),
            wide,
            &[0x0F, 0x2A],
            to.0,
            Rm::R(from as u8),
            false,
        );
    }

    /// `from` cut to a signed integer; the lowest one where it does not fit.
    pub fn float_to_int(&mut self, float: Float, size: Size, to: Reg, from: Xmm) {
        let prefix = if float == Float::F32 { 0xF3 } else { 0xF2 };
        let wide = size == Size::B8;
        self.op(
            Some(prefix),
            wide,
            &[0x0F, 0x2C],
            to as u8,
            Rm::R(from.0),
            false,
        );
    }

    /// `from`, a float of the width `of`, as one of the other width.
    pub fn float_to_float(&mut self, of: Float, to: Xmm, from: Xmm) {
        self.sse(of, 0x5A, to.0, Rm::R(from.0));
    }

    pub fn round(&mut self, mode: Round, float: Float, to: Xmm, from: Xmm) {
        let opcode = if float == Float::F32 { 0x0A } else { 0x0B };
        let rm = Rm::R(from.0);
        self.op(Some(0x66), false, &[0x0F, 0x3A, opcode], to.0, rm, false);
        self.code.push(mode as u8);
    }

    /// `xorps`, which clears a register with itself.
    pub fn fxor(&mut self, to: Xmm, from: Xmm) {
        self.op(None, false, &[0x0F, 0x57], to.0, Rm::R(from.0), false);
    }

    pub fn fand(&mut self, to: Xmm, from: Xmm) {
        self.op(None, false, &[0x0F, 0x54], to.0, Rm::R(from.0), false);
    }

    /// Copies `rcx` bytes from `[rsi]` to `[rdi]`, upwards.
    pub fn rep_movsb(&mut self) {
        self.code.extend([0xF3, 0xA4]);
    }

    /// Writes `al` to `rcx` bytes from `[rdi]` up.
    pub fn rep_stosb(&mut self) {
        self.code.extend([0xF3, 0xAA]);
    }

    // Vectors.

    pub fn packed(&mut self, op: Packed, to: Xmm, from: Xmm) {
        assert!(!op.has_byte(), "{op:?} takes a byte");
        let (prefix, opcode) = op.form();
        let prefix = (prefix != 0).then_some(prefix);
        self.op(prefix, false, opcode, to.0, Rm::R(from.0), false);
    }

    /// As [`Asm::packed`], for the operations with a byte.
    pub fn packed_by(&mut self, op: Packed, to: Xmm, from: Xmm, by: u8) {
        assert!(op.has_byte(), "{op:?} takes no byte");
        let (prefix, opcode) = op.form();
        let prefix = (prefix != 0).then_some(prefix);
        self.op(prefix, false, opcode, to.0, Rm::R(from.0), false);
        self.code.push(by);
    }

    /// Shifts the lanes of 32 or 64 bits.
    pub fn shift_lanes(&mut self, op: Shift, lane: Size, x: Xmm, by: u8) {
        let opcode = match lane {
            Size::B4 => 0x72,
            Size::B8 => 0x73,
        };
        let part = match op {
            Shift::Shl => 6,
            Shift::Shr => 2,
            _ => panic!("lanes shift with zeros here, not by {op:?}"),
        };
        self.op(Some(0x66), false, &[0x0F, opcode], part, Rm::R(x.0), false);
        self.code.push(by);
    }

    /// The whole number at `lane`, with zeros above it.
    pub fn lane_to_int(&mut self, lane: Lane, to: Reg, from: Xmm, k: u8) {
        let (opcode, wide): (&[u8], bool) = match lane {
            Lane::B1 => (&[0x0F, 0x3A, 0x14], false),
            Lane::B2 => (&[0x0F, 0x3A, 0x15], false),
            Lane::B4 => (&[0x0F, 0x3A, 0x16], false),
            Lane::B8 => (&[0x0F, 0x3A, 0x16], true),
        };
        self.op(Some(0x66), wide, opcode, from.0, Rm::R(to as u8), false);
        self.code.push(k);
    }

    pub fn int_to_lane(&mut self, lane: Lane, to: Xmm, from: Reg, k: u8) {
        let (opcode, wide): (&[u8], bool) = match lane {
            Lane::B1 => (&[0x0F, 0x3A, 0x20], false),
            Lane::B2 => (&[0x0F, 0xC4], false),
            Lane::B4 => (&[0x0F, 0x3A, 0x22], false),
            Lane::B8 => (&[0x0F, 0x3A, 0x22], true),
        };
        self.op(Some(0x66), wide, opcode, to.0, Rm::R(from as u8), false);
        self.code.push(k);
    }

    // Control.

    pub fn label(&mut self) -> Label {
        self.labels.push(UNBOUND);
        Label(self.labels.len() as u32 - 1)
    }

    /// Puts `l` here.
    pub fn bind(&mut self, l: Label) {
        let here = self.here();
        self.tested = None;
        let at = &mut self.labels[l.0 as usize];
        assert!(*at == UNBOUND, "a label with two places");
        *at = here;
    }

    pub fn jmp(&mut self, to: Label) {
        self.jump(&[0xEB], &[0xE9], to);
    }

    pub fn jcc(&mut self, cond: Cond, to: Label) {
        self.jump(&[0x70 | cond as u8], &[0x0F, 0x80 | cond as u8], to);
    }

    fn jump(&mut self, short: &[u8], long: &[u8], to: Label) {
        let target = self.labels[to.0 as usize];
        if target != UNBOUND {
            let by = i64::from(target) - i64::from(self.here()) - 2;
            if let Ok(by) = i8::try_from(by) {
                self.code.extend(short);
                self.code.push(by as u8);
                return;
            }
        }
        self.code.extend(long);
        self.code.extend([0; 4]);
        let end = self.here();
        match target {
            UNBOUND => self.jumps.push((end, to)),
            at => self.patch(end, at),
        }
    }

    /// Jumps to `to[index]`. `index` must be in range, and holds nothing after, as `room`.
    pub fn jump_table(&mut self, index: Reg, room: Reg, to: &[Label]) {
        let table = self.label();
        let r = room as u8;
        self.code
            .extend([0x48 | (r >> 3) << 2, 0x8D, (r & 7) << 3 | 5]);
        self.code.extend([0; 4]);
        let end = self.here();
        self.jumps.push((end, table));
        let cell = Mem::at(room, 0).plus(index, 2);
        self.load_narrow(Some(Size::B8), Narrow::B4, index, cell);
        self.alu(Alu::Add, Size::B8, room, index);
        self.jmp_reg(room);
        self.bind(table);
        let start = self.here();
        for &l in to {
            self.cells.push((self.here(), start, l));
            self.code.extend([0; 4]);
        }
    }

    pub fn jmp_reg(&mut self, to: Reg) {
        self.op(None, false, &[0xFF], 4, Rm::R(to as u8), false);
    }

    pub fn call(&mut self, symbol: u32) {
        self.code.push(0xE8);
        self.symbol(symbol);
    }

    pub fn call_reg(&mut self, to: Reg) {
        self.op(None, false, &[0xFF], 2, Rm::R(to as u8), false);
    }

    pub fn call_mem(&mut self, to: Mem) {
        self.op(None, false, &[0xFF], 2, Rm::M(to), false);
    }

    pub fn ret(&mut self) {
        self.code.push(0xC3);
    }

    /// Stops the program with an illegal instruction: a place no run reaches.
    pub fn ud2(&mut self) {
        self.code.extend([0x0F, 0x0B]);
    }

    pub fn syscall(&mut self) {
        self.code.extend([0x0F, 0x05]);
    }

    fn symbol(&mut self, symbol: u32) {
        let at = self.here();
        self.relocs.push(Reloc { at, symbol });
        self.code.extend([0; 4]);
    }
}
