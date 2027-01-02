//! The encoder: one method per form of instruction, writing into one buffer.
//!
//! Only what the baseline (x86-64-v2) has. A jump forward takes the 32-bit form,
//! since its distance is not known; a jump back takes the short form where it
//! reaches. `tests/encodings.rs` holds each form against LLVM's assembler.

use super::packed::Packed;
use super::{enter, runtime, ROOM};
use crate::func::{Code, Gen, Step, Test};
use crate::target::{
    Abi, Alu, Cond, Float, FloatOp, Frame, Label, Lane, Locals, Mark, Mem, Narrow, Reg, Reloc,
    Round, Shift, Size, Target, Xmm,
};
use wasmparser::{FuncType, Operator, ValType};

/// The general registers, by their numbers in the encoding.
#[allow(non_upper_case_globals)]
impl Reg {
    pub const Rax: Reg = Reg(0);
    pub const Rcx: Reg = Reg(1);
    pub const Rdx: Reg = Reg(2);
    pub const Rbx: Reg = Reg(3);
    pub const Rsp: Reg = Reg(4);
    pub const Rbp: Reg = Reg(5);
    pub const Rsi: Reg = Reg(6);
    pub const Rdi: Reg = Reg(7);
    pub const R8: Reg = Reg(8);
    pub const R9: Reg = Reg(9);
    pub const R10: Reg = Reg(10);
    pub const R11: Reg = Reg(11);
    pub const R12: Reg = Reg(12);
    pub const R13: Reg = Reg(13);
    pub const R14: Reg = Reg(14);
    pub const R15: Reg = Reg(15);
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
    /// The labels in the order of their places.
    bound: Vec<Label>,
    /// Where [`Target::mark`] was asked for.
    marked: Option<u32>,
    /// Jumps to a label not bound yet, or to one before the mark from behind it: the end of the 32-bit field, and the label.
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
            Rm::M(m) => {
                let index = m.index.map_or(0, |(i, _)| i.0);
                assert!(index != Reg::Rsp.0, "`rsp` as an index");
                (index, m.base.0)
            }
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
        let base = m.base.0 & 7;
        // A base of `rbp` or `r13` with no displacement means another form.
        let mode = match m.disp {
            0 if base != 5 => 0,
            -128..=127 => 1,
            _ => 2,
        };
        match m.index {
            None if base != 4 => self.code.push(mode << 6 | reg << 3 | base),
            index => {
                let (i, shift) = index.map_or((4, 0), |(i, s)| (i.0 & 7, s));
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
        self.op(None, wide, opcode, to.0, rm, low);
    }

    pub fn lea(&mut self, size: Size, to: Reg, of: Mem) {
        self.int(size, &[0x8D], to.0, Rm::M(of));
    }

    /// The address of `symbol`.
    pub fn lea_symbol(&mut self, to: Reg, symbol: u32) {
        let r = to.0;
        self.code
            .extend([0x48 | (r >> 3) << 2, 0x8D, (r & 7) << 3 | 5]);
        self.symbol(symbol);
    }

    /// Sets the whole of `to` to 1 or 0. It keeps the flags.
    pub fn set_cond(&mut self, cond: Cond, to: Reg) {
        let low = to.0 > 3;
        self.op(None, false, &[0x0F, 0x90 | cond as u8], 0, Rm::R(to.0), low);
        self.extend(None, Narrow::B1, to, to);
    }

    pub fn cmov(&mut self, cond: Cond, size: Size, to: Reg, from: Reg) {
        self.int(size, &[0x0F, 0x40 | cond as u8], to.0, Rm::R(from.0));
    }

    pub fn push(&mut self, r: Reg) {
        if r.0 > 7 {
            self.code.push(0x41);
        }
        self.code.push(0x50 | r.0 & 7);
    }

    pub fn pop(&mut self, r: Reg) {
        if r.0 > 7 {
            self.code.push(0x41);
        }
        self.code.push(0x58 | r.0 & 7);
    }

    // Integers.

    pub fn alu(&mut self, op: Alu, size: Size, to: Reg, from: Reg) {
        self.int(size, &[(op as u8) << 3 | 3], to.0, Rm::R(from.0));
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
        self.int(size, &[(op as u8) << 3 | 3], to.0, Rm::M(from));
    }

    pub fn alu_imm(&mut self, op: Alu, size: Size, to: Reg, value: i32) {
        self.alu_imm_rm(op, size, Rm::R(to.0), value);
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
        self.int(size, &[0x85], b.0, Rm::R(a.0));
    }

    pub fn test_imm(&mut self, size: Size, a: Reg, value: i32) {
        self.int(size, &[0xF7], 0, Rm::R(a.0));
        self.code.extend(value.to_le_bytes());
    }

    pub fn imul(&mut self, size: Size, to: Reg, from: Reg) {
        self.int(size, &[0x0F, 0xAF], to.0, Rm::R(from.0));
    }

    /// `to = from * value`.
    pub fn imul_imm(&mut self, size: Size, to: Reg, from: Reg, value: i32) {
        if let Ok(v) = i8::try_from(value) {
            self.int(size, &[0x6B], to.0, Rm::R(from.0));
            self.code.push(v as u8);
        } else {
            self.int(size, &[0x69], to.0, Rm::R(from.0));
            self.code.extend(value.to_le_bytes());
        }
    }

    pub fn unary(&mut self, op: Unary, size: Size, r: Reg) {
        self.int(size, &[0xF7], op as u8, Rm::R(r.0));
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
        self.int(size, &[0xC1], op as u8, Rm::R(r.0));
        self.code.push(by);
    }

    /// Shifts by `cl`.
    pub fn shift_cl(&mut self, op: Shift, size: Size, r: Reg) {
        self.int(size, &[0xD3], op as u8, Rm::R(r.0));
    }

    pub fn bits(&mut self, op: Bits, size: Size, to: Reg, from: Reg) {
        let (prefix, opcode) = match op {
            Bits::Popcnt => (Some(0xF3), 0xB8),
            Bits::Bsf => (None, 0xBC),
            Bits::Bsr => (None, 0xBD),
        };
        let wide = size == Size::B8;
        self.op(prefix, wide, &[0x0F, opcode], to.0, Rm::R(from.0), false);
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
            Rm::R(from.0),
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
            to.0,
            Rm::R(from.0),
            false,
        );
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
        self.op(Some(0x66), wide, opcode, from.0, Rm::R(to.0), false);
        self.code.push(k);
    }

    // Control.

    fn jump(&mut self, short: &[u8], long: &[u8], to: Label) {
        let mut target = self.labels[to.0 as usize];
        if self.marked.is_some_and(|m| target <= m) {
            target = UNBOUND;
        }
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

    pub fn jmp_reg(&mut self, to: Reg) {
        self.op(None, false, &[0xFF], 4, Rm::R(to.0), false);
    }

    pub fn call_reg(&mut self, to: Reg) {
        self.op(None, false, &[0xFF], 2, Rm::R(to.0), false);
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

impl Target for Asm {
    const LOCALS: Locals = Locals {
        ints: &[
            Reg::R8,
            Reg::R9,
            Reg::Rdi,
            Reg::R10,
            Reg::Rbx,
            Reg::Rbp,
            Reg::R12,
            Reg::R13,
        ],
        floats: &[
            Xmm(8),
            Xmm(9),
            Xmm(10),
            Xmm(11),
            Xmm(12),
            Xmm(13),
            Xmm(14),
            Xmm(15),
        ],
        lost: (4, 4),
    };
    /// The first five are C's second to sixth, so a call of the host moves none of them.
    const ARGS: &'static [Reg] = &[Reg::Rsi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9, Reg::Rax];
    const RESULTS: &'static [Reg] = &[Reg::Rax, Reg::Rdx, Reg::Rcx, Reg::Rsi, Reg::R8, Reg::R9];
    const FLOAT_TEMPS: u8 = 7;
    const ROOM: Reg = ROOM;
    const FLOAT_ROOM: Xmm = super::FLOAT_ROOM;
    const MEMORY: Reg = Reg::R15;
    const INSTANCE: Reg = Reg::R14;
    const STACK: Reg = Reg::Rsp;
    const FLOATS: [Test; 4] = [
        Test::Is(Cond::A),
        Test::Is(Cond::Ae),
        Test::FloatsEqual,
        Test::FloatsDiffer,
    ];
    const FILL: u8 = 0xCC;
    /// The call is relative to its end.
    const ELF: (u16, u64, i64) = (62, 4, -4);
    const FUSED: bool = false;
    const BOTH: bool = true;
    const PAGE: u64 = 4096;

    /// Where no call takes an argument in them, the last two hold locals.
    fn temps(few: bool) -> (&'static [Reg], usize) {
        const TEMPS: [Reg; 6] = [Reg::Rax, Reg::Rcx, Reg::Rdx, Reg::Rsi, Reg::R8, Reg::R9];
        if few {
            (&TEMPS[..4], 0)
        } else {
            (&TEMPS, 2)
        }
    }

    fn patch(field: &mut [u8], by: i64) -> bool {
        let by = i32::try_from(by - 4);
        if let Ok(by) = by {
            field[..4].copy_from_slice(&by.to_le_bytes());
        }
        by.is_ok()
    }

    fn code(&self) -> &[u8] {
        &self.code
    }

    fn finish(mut self) -> Result<(Vec<u8>, Vec<Reloc>), String> {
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
        Ok((self.code, self.relocs))
    }

    fn mov(&mut self, size: Size, to: Reg, from: Reg) {
        self.int(size, &[0x8B], to.0, Rm::R(from.0));
    }

    fn mov_imm(&mut self, to: Reg, value: i64) {
        let r = to.0;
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

    fn load(&mut self, size: Size, to: Reg, from: Mem) {
        self.int(size, &[0x8B], to.0, Rm::M(from));
    }

    fn store(&mut self, size: Size, to: Mem, from: Reg) {
        self.int(size, &[0x89], from.0, Rm::M(to));
    }

    fn store_imm(&mut self, size: Size, to: Mem, value: i32) {
        self.int(size, &[0xC7], 0, Rm::M(to));
        self.code.extend(value.to_le_bytes());
    }

    fn load_narrow(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Mem) {
        self.extend_rm(signed, narrow, to, Rm::M(from), false);
    }

    fn extend(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Reg) {
        let low = narrow == Narrow::B1 && from.0 > 3;
        self.extend_rm(signed, narrow, to, Rm::R(from.0), low);
    }

    fn store_narrow(&mut self, narrow: Narrow, to: Mem, from: Reg) {
        let (prefix, opcode) = match narrow {
            Narrow::B1 => (None, 0x88),
            Narrow::B2 => (Some(0x66), 0x89),
            Narrow::B4 => (None, 0x89),
        };
        let low = narrow == Narrow::B1 && from.0 > 3;
        self.op(prefix, false, &[opcode], from.0, Rm::M(to), low);
    }

    fn set(&mut self, t: Test, to: Reg) {
        // Equal floats have no order without a NaN, too.
        let (cond, otherwise) = match t {
            Test::Is(c) => return self.set_cond(c, to),
            Test::FloatsEqual => (Cond::Np, 0),
            Test::FloatsDiffer => (Cond::P, 1),
        };
        self.set_cond(cond, to);
        self.mov_imm(ROOM, otherwise);
        self.cmov(Cond::Ne, Size::B4, to, ROOM);
    }

    fn fload(&mut self, float: Float, to: Xmm, from: Mem) {
        self.sse(float, 0x10, to.0, Rm::M(from));
    }

    fn fstore(&mut self, float: Float, to: Mem, from: Xmm) {
        self.sse(float, 0x11, from.0, Rm::M(to));
    }

    fn vload(&mut self, to: Xmm, from: Mem) {
        self.op(None, false, &[0x0F, 0x10], to.0, Rm::M(from), false);
    }

    fn vstore(&mut self, to: Mem, from: Xmm) {
        self.op(None, false, &[0x0F, 0x11], from.0, Rm::M(to), false);
    }

    fn round(&mut self, mode: Round, float: Float, to: Xmm, from: Xmm) {
        let opcode = if float == Float::F32 { 0x0A } else { 0x0B };
        let rm = Rm::R(from.0);
        self.op(Some(0x66), false, &[0x0F, 0x3A, opcode], to.0, rm, false);
        self.code.push(mode as u8);
    }

    fn float_to_float(&mut self, of: Float, to: Xmm, from: Xmm) {
        self.sse(of, 0x5A, to.0, Rm::R(from.0));
    }

    fn int_to_bits(&mut self, size: Size, to: Xmm, from: Reg) {
        let wide = size == Size::B8;
        self.op(Some(0x66), wide, &[0x0F, 0x6E], to.0, Rm::R(from.0), false);
    }

    fn bits_to_int(&mut self, size: Size, to: Reg, from: Xmm) {
        let wide = size == Size::B8;
        self.op(Some(0x66), wide, &[0x0F, 0x7E], from.0, Rm::R(to.0), false);
    }

    fn int_to_lane(&mut self, lane: Lane, to: Xmm, from: Reg, k: u8) {
        let (opcode, wide): (&[u8], bool) = match lane {
            Lane::B1 => (&[0x0F, 0x3A, 0x20], false),
            Lane::B2 => (&[0x0F, 0xC4], false),
            Lane::B4 => (&[0x0F, 0x3A, 0x22], false),
            Lane::B8 => (&[0x0F, 0x3A, 0x22], true),
        };
        self.op(Some(0x66), wide, opcode, to.0, Rm::R(from.0), false);
        self.code.push(k);
    }

    fn label(&mut self) -> Label {
        self.labels.push(UNBOUND);
        Label(self.labels.len() as u32 - 1)
    }

    fn bind(&mut self, l: Label) {
        let mut here = self.here();
        self.tested = None;
        self.bound.push(l);
        // A jump to the next instruction does nothing.
        if self.jumps.last() == Some(&(here, l)) && self.code[here as usize - 5] == 0xE9 {
            self.jumps.pop();
            let past = here;
            here -= 5;
            self.code.truncate(here as usize);
            // The labels after the jump move with it.
            self.labels[l.0 as usize] = past;
            for b in self.bound.iter().rev() {
                let at = &mut self.labels[b.0 as usize];
                if *at != past {
                    break;
                }
                *at = here;
            }
            return;
        }
        let at = &mut self.labels[l.0 as usize];
        assert!(*at == UNBOUND, "a label with two places");
        *at = here;
    }

    fn mark(&mut self) -> Mark {
        self.tested = None;
        self.marked = Some(self.here());
        Mark {
            at: self.here(),
            labels: self.bound.len(),
            jumps: self.jumps.len(),
            relocs: self.relocs.len(),
            cells: self.cells.len(),
        }
    }

    fn insert(&mut self, m: Mark, code: &[u8]) {
        let (at, by) = (m.at as usize, code.len() as u32);
        self.code.splice(at..at, code.iter().copied());
        for l in &self.bound[m.labels..] {
            self.labels[l.0 as usize] += by;
        }
        for (at, _) in &mut self.jumps[m.jumps..] {
            *at += by;
        }
        for r in &mut self.relocs[m.relocs..] {
            r.at += by;
        }
        for (at, start, _) in &mut self.cells[m.cells..] {
            *at += by;
            *start += by;
        }
    }

    fn jmp(&mut self, to: Label) {
        self.jump(&[0xEB], &[0xE9], to);
    }

    fn jcc(&mut self, cond: Cond, to: Label) {
        self.jump(&[0x70 | cond as u8], &[0x0F, 0x80 | cond as u8], to);
    }

    fn jump_table(&mut self, index: Reg, room: Reg, to: &[Label]) {
        let table = self.label();
        let r = room.0;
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

    fn call(&mut self, symbol: u32) {
        self.code.push(0xE8);
        self.symbol(symbol);
    }

    fn choose(&mut self, cond: Cond, to: Reg, a: Reg, b: Reg) {
        if to != a {
            self.mov(Size::B8, to, a);
        }
        self.cmov(cond.inverse(), Size::B8, to, b);
    }

    fn zero(&mut self, to: Reg) {
        self.alu(Alu::Xor, Size::B4, to, to);
    }

    fn compute(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Reg) {
        if op == Alu::Add && to != a {
            return self.scaled(size, to, a, b, 0);
        }
        if to != a {
            self.mov(size, to, a);
        }
        self.alu(op, size, to, b);
    }

    fn compute_imm(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: i32) {
        let sum = match op {
            Alu::Add => Some(b),
            Alu::Sub => b.checked_neg(),
            _ => None,
        };
        match sum {
            Some(b) if to != a => self.lea(size, to, Mem::at(a, b)),
            _ => {
                if to != a {
                    self.mov(size, to, a);
                }
                self.alu_imm(op, size, to, b);
            }
        }
    }

    fn compute_mem(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Mem) {
        if to != a {
            self.mov(size, to, a);
        }
        self.alu_mem(op, size, to, b);
    }

    fn subtract_from(&mut self, size: Size, to: Reg, a: i32, b: Reg) {
        if to != b {
            self.mov(size, to, b);
        }
        self.unary(Unary::Neg, size, to);
        if a != 0 {
            self.alu_imm(Alu::Add, size, to, a);
        }
    }

    fn multiply(&mut self, size: Size, to: Reg, a: Reg, b: Reg) {
        if to != a {
            self.mov(size, to, a);
        }
        self.imul(size, to, b);
    }

    fn multiply_add(&mut self, _: bool, _: Size, _: Reg, _: Reg, _: Reg, _: Reg) {
        unreachable!("this processor has no such instruction for whole numbers")
    }

    fn multiply_imm(&mut self, size: Size, to: Reg, a: Reg, b: i32) {
        if b <= 0 || b & (b - 1) != 0 {
            return self.imul_imm(size, to, a, b);
        }
        if to != a {
            self.mov(size, to, a);
        }
        if b > 1 {
            self.shift_imm(Shift::Shl, size, to, b.trailing_zeros() as u8);
        }
    }

    fn scaled(&mut self, size: Size, to: Reg, base: Reg, index: Reg, by: u8) {
        self.lea(size, to, Mem::at(base, 0).plus(index, by));
    }

    fn compare(&mut self, size: Size, a: Reg, b: Reg) {
        self.alu(Alu::Cmp, size, a, b);
    }

    fn compare_imm(&mut self, size: Size, a: Reg, b: i32) {
        if b == 0 {
            self.test_zero(size, a);
        } else {
            self.alu_imm(Alu::Cmp, size, a, b);
        }
    }

    fn compare_mem(&mut self, size: Size, a: Reg, b: Mem) {
        self.alu_mem(Alu::Cmp, size, a, b);
    }

    fn fmov(&mut self, to: Xmm, from: Xmm) {
        self.movaps(to, from);
    }

    fn fzero(&mut self, to: Xmm) {
        self.fxor(to, to);
    }

    fn float_compute(&mut self, op: FloatOp, float: Float, to: Xmm, a: Xmm, b: Xmm) {
        if to != a {
            self.movaps(to, a);
        }
        self.float(op, float, to, b);
    }

    fn sqrt(&mut self, float: Float, to: Xmm, from: Xmm) {
        self.float(FloatOp::Sqrt, float, to, from);
    }

    fn compare_floats(&mut self, float: Float, a: Xmm, b: Xmm) {
        self.fcmp(float, a, b);
    }

    fn frame(f: &Frame) -> i32 {
        let size = f.above + 16 * f.kept.len() as i32;
        // A call finds the stack at a multiple of 16.
        if (size + 8 * f.saved.len() as i32) % 16 == 8 {
            size
        } else {
            size + 8
        }
    }

    fn first_argument(f: &Frame, size: i32) -> i32 {
        size + 8 * f.saved.len() as i32 + 8
    }

    fn enter(&mut self, f: &Frame, size: i32) -> Vec<Step> {
        let steps = enter(self, f.saved, size);
        for (x, at) in f.kept.iter().zip((f.above..).step_by(16)) {
            self.vstore(Mem::at(Reg::Rsp, at), *x);
        }
        steps
    }

    fn leave(&mut self, f: &Frame, size: i32) {
        for (x, at) in f.kept.iter().zip((f.above..).step_by(16)) {
            self.vload(*x, Mem::at(Reg::Rsp, at));
        }
        if size > 0 {
            self.alu_imm(Alu::Add, Size::B8, Reg::Rsp, size);
        }
        for r in f.saved.iter().rev() {
            self.pop(*r);
        }
        self.ret();
    }

    fn shift(g: &mut Gen<Self>, op: Shift, ty: ValType) {
        g.shift(op, ty);
    }

    fn divide(g: &mut Gen<Self>, ty: ValType, signed: bool, rest: bool) {
        g.divide(ty, signed, rest);
    }

    fn zeros(g: &mut Gen<Self>, ty: ValType, last: bool) {
        g.scan(if last { Bits::Bsf } else { Bits::Bsr }, ty);
    }

    fn ones(g: &mut Gen<Self>, ty: ValType) {
        g.int_unary(ty, |a, to, r| {
            a.bits(Bits::Popcnt, crate::func::size(ty), to, r)
        });
    }

    fn sign(g: &mut Gen<Self>, ty: ValType, clear: bool) {
        g.sign(ty, clear);
    }

    fn float_from_int(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool) {
        g.float_from_int(from, ty, signed);
    }

    fn cut(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool) {
        if signed {
            g.cut(from, ty);
        } else {
            g.cut_unsigned(from);
        }
    }

    fn vector(g: &mut Gen<Self>, op: &Operator) -> Result<(), String> {
        g.vector_op(op)
    }

    fn to_c(
        ty: &FuncType,
        symbol: u32,
        first: crate::target::First,
        abi: Abi,
    ) -> Result<Code, String> {
        runtime::to_c(ty, symbol, first, abi)
    }

    fn from_c(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String> {
        runtime::from_c(ty, symbol, abi)
    }

    fn from_words(ty: &FuncType, symbol: u32, abi: Abi) -> Result<Code, String> {
        runtime::from_words(ty, symbol, abi)
    }

    fn give_up(abi: Abi) -> Code {
        runtime::give_up(abi)
    }

    fn end(number: i64, symbol: u32, abi: Abi) -> Code {
        runtime::end(number, symbol, abi)
    }

    fn bytes(copy: bool) -> Code {
        if copy {
            runtime::copy()
        } else {
            runtime::fill()
        }
    }
}
