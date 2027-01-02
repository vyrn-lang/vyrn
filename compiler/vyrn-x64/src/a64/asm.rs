//! The encoder for AArch64: each instruction is one word of 32 bits.
//!
//! An operand that no instruction holds, as a large constant or a far place in memory, goes
//! through `x16` or `x17`, which no value lives in. `tests/encodings.rs` holds each form
//! against LLVM's assembler.

use super::{neon::Neon, runtime, ROOM};
use crate::func::{Code, Gen, Step, Test};
use crate::target::{
    Abi, Alu, Cond, Float, FloatOp, Frame, Label, Lane, Locals, Mark, Mem, Narrow, Reg, Reloc,
    Round, Shift, Size, Target, Xmm,
};
use wasmparser::{FuncType, Operator, ValType};

/// The registers an instruction with a far operand takes.
const FAR: Reg = Reg(16);
const WIDE: Reg = Reg(17);
/// The stack pointer in an address, and 0 or no result elsewhere.
pub const SP: Reg = Reg(31);
pub const ZERO: Reg = Reg(31);
pub const LINK: Reg = Reg(30);

const UNBOUND: u32 = u32::MAX;
/// What one access of a stack may skip: behind a stack lies one closed page.
const STACK_PAGE: i32 = 4096;

/// Which bits of a jump hold its distance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    /// 26 bits from 0, in words.
    Far,
    /// 19 bits from 5, in words.
    Near,
    /// The bytes to a table, for `adr`.
    Table,
}

/// The code of one function under construction.
#[derive(Default)]
pub struct Asm {
    code: Vec<u8>,
    labels: Vec<u32>,
    /// The labels in the order of their places.
    bound: Vec<Label>,
    /// Jumps to a label not bound yet.
    jumps: Vec<(u32, Label, Field)>,
    relocs: Vec<Reloc>,
    /// Cells of jump tables: where, the start of the table, and the label.
    cells: Vec<(u32, u32, Label)>,
    /// The base and the index whose sum `x16` holds.
    sum: Option<(Reg, Reg, u8)>,
    /// A register just compared with 0, and where the code was then: a jump may do that
    /// itself.
    tested: Option<(Reg, Size, u32)>,
}

/// An address as a load or a store takes it.
enum Place {
    /// A multiple of the size.
    Up(Reg, u32),
    Near(Reg, i32),
    Index(Reg, Reg, bool),
}

fn sf(size: Size) -> u32 {
    if size == Size::B8 {
        1 << 31
    } else {
        0
    }
}

fn r(x: Reg) -> u32 {
    u32::from(x.0)
}

fn v(x: Xmm) -> u32 {
    u32::from(x.0)
}

/// The number of a condition after a comparison.
fn condition(c: Cond) -> u32 {
    match c {
        Cond::E => 0,
        Cond::Ne => 1,
        Cond::Ae => 2,
        Cond::B => 3,
        Cond::S => 4,
        Cond::Ns => 5,
        Cond::O | Cond::P => 6,
        Cond::No | Cond::Np => 7,
        Cond::A => 8,
        Cond::Be => 9,
        Cond::Ge => 10,
        Cond::L => 11,
        Cond::G => 12,
        Cond::Le => 13,
    }
}

/// `value` as the constant of an `and`, `orr` or `eor`: a run of ones, turned, in each part
/// of 2 to 64 bits.
fn mask(size: Size, value: u64) -> Option<u32> {
    let value = match size {
        Size::B4 => (value & 0xFFFF_FFFF) | value << 32,
        Size::B8 => value,
    };
    if value == 0 || value == u64::MAX {
        return None;
    }
    let mut part = 64;
    while part > 2 && value == value.rotate_right(part / 2) {
        part /= 2;
    }
    let low = u64::MAX >> (64 - part);
    let ones = (value & low).count_ones();
    // Turned right by `turn`, a run from bit 0 is the value.
    let run = u64::MAX >> (64 - ones);
    let turn = |x: u64, by: u32| (x >> by | x << ((part - by) % 64)) & low;
    let turn = (0..part)
        .find(|k| *k == 0 && value & low == run || *k > 0 && turn(run, *k) == value & low)?;
    let kind = !(2 * part - 1) & 0x3F;
    let n = u32::from(part == 64);
    Some(n << 22 | turn << 16 | (kind | (ones - 1)) << 10)
}

impl Asm {
    pub fn new() -> Asm {
        Asm::default()
    }

    fn here(&self) -> u32 {
        u32::try_from(self.code.len()).expect("a function of less than 4 GiB")
    }

    /// Writes one instruction. Its low bits name the register it writes, or one it reads.
    pub fn put(&mut self, word: u32) {
        let to = (word & 31) as u8;
        if self
            .sum
            .is_some_and(|(b, i, _)| [b.0, i.0, FAR.0].contains(&to))
        {
            self.sum = None;
        }
        self.code.extend(word.to_le_bytes());
    }

    /// `op` on whole registers: `to = a op (b << by)`.
    pub fn three(&mut self, op: u32, size: Size, to: Reg, a: Reg, b: Reg) {
        self.put(op | sf(size) | r(b) << 16 | r(a) << 5 | r(to));
    }

    /// Adds or takes off a constant below 2^12, or a multiple of 2^12 below 2^24. `a` and
    /// `to` may be the stack pointer.
    fn add_small(&mut self, sub: bool, size: Size, to: Reg, a: Reg, b: u32) {
        let (shift, b) = if b < 1 << 12 {
            (0, b)
        } else {
            (1 << 22, b >> 12)
        };
        let op = 0x1100_0000 | u32::from(sub) << 30 | shift;
        self.put(op | sf(size) | b << 10 | r(a) << 5 | r(to));
    }

    fn is_small(b: u32) -> bool {
        b < 1 << 12 || b & 0xFFF == 0 && b < 1 << 24
    }

    /// `to = a + b` for any `b`. `to` may be the stack pointer.
    pub fn add_imm(&mut self, size: Size, to: Reg, a: Reg, b: i32) {
        let (sub, n) = (b < 0, b.unsigned_abs());
        if Self::is_small(n) {
            self.add_small(sub, size, to, a, n);
        } else if n < 1 << 24 {
            self.add_small(sub, size, to, a, n & !0xFFF);
            self.add_small(sub, size, to, to, n & 0xFFF);
        } else {
            self.mov_imm(WIDE, i64::from(n));
            // The form whose operands may be the stack pointer.
            let op = 0x0B20_6000 | u32::from(sub) << 30;
            self.three(op, size, to, a, WIDE);
        }
    }

    /// The address of `m` for an access of `2^log` bytes. It may take `x16` and `x17`.
    fn place(&mut self, m: Mem, log: u32) -> Place {
        let mut base = m.base;
        if let Some((i, shift)) = m.index {
            if m.disp == 0 && (shift == 0 || u32::from(shift) == log) {
                return Place::Index(base, i, shift > 0);
            }
            if self.sum != Some((base, i, shift)) {
                self.scaled(Size::B8, FAR, base, i, shift);
                self.sum = Some((m.base, i, shift));
            }
            base = FAR;
        }
        let d = m.disp;
        if d >= 0 && d & ((1 << log) - 1) == 0 && d >> log < 1 << 12 {
            return Place::Up(base, (d >> log) as u32);
        }
        if (-256..256).contains(&d) {
            return Place::Near(base, d);
        }
        self.mov_imm(WIDE, i64::from(d));
        Place::Index(base, WIDE, false)
    }

    /// A load or a store of `2^log` bytes, whose form `op` is that with a scaled constant.
    fn access(&mut self, op: u32, log: u32, reg: u32, m: Mem) {
        let place = self.place(m, log);
        self.access_at(op, reg, place);
    }

    fn access_at(&mut self, op: u32, reg: u32, place: Place) {
        let sum = self.sum;
        match place {
            Place::Up(b, k) => self.put(op | k << 10 | r(b) << 5 | reg),
            Place::Near(b, d) => {
                self.put((op & !(1 << 24)) | (d as u32 & 0x1FF) << 12 | r(b) << 5 | reg);
            }
            Place::Index(b, i, scaled) => {
                let form = 0x0020_6800 | u32::from(scaled) << 12;
                self.put((op & !(1 << 24)) | form | r(i) << 16 | r(b) << 5 | reg);
            }
        }
        // A store changes no register, nor does a load of a vector.
        if op & 1 << 26 != 0 || op >> 22 & 3 == 0 {
            self.sum = sum;
        }
    }

    /// `ldp` or `stp` of two vectors, or of two words, `at` a multiple of their size.
    pub fn pair(&mut self, load: bool, vector: bool, a: u8, b: u8, base: Reg, at: i32) {
        let (op, log) = if vector {
            (0xAD00_0000, 4)
        } else {
            (0xA900_0000, 3)
        };
        let k = (at >> log) as u32 & 0x7F;
        let op = op | u32::from(load) << 22;
        self.put(op | k << 15 | u32::from(b) << 10 | r(base) << 5 | u32::from(a));
        self.sum = None;
    }

    pub fn csel(&mut self, cond: Cond, size: Size, to: Reg, a: Reg, b: Reg) {
        self.three(0x1A80_0000 | condition(cond) << 12, size, to, a, b);
    }

    /// The upper half of a product of 64 bits.
    pub fn high(&mut self, signed: bool, to: Reg, a: Reg, b: Reg) {
        self.three(
            if signed { 0x1B40_7C00 } else { 0x1BC0_7C00 },
            Size::B8,
            to,
            a,
            b,
        );
    }

    pub fn quotient(&mut self, signed: bool, size: Size, to: Reg, a: Reg, b: Reg) {
        self.three(0x1AC0_0800 | u32::from(signed) << 10, size, to, a, b);
    }

    pub fn shift_imm(&mut self, op: Shift, size: Size, to: Reg, a: Reg, by: u8) {
        let bits = if size == Size::B8 { 64 } else { 32 };
        let by = u32::from(by);
        assert!(by < bits, "a shift by {by}");
        let field = |op: u32, turn: u32, last: u32| {
            let wide = if size == Size::B8 { 1 << 22 } else { 0 };
            op | sf(size) | wide | turn << 16 | last << 10 | r(a) << 5 | r(to)
        };
        let word = match op {
            Shift::Shl => field(0x5300_0000, (bits - by) % bits, bits - 1 - by),
            Shift::Shr => field(0x5300_0000, by, bits - 1),
            Shift::Sar => field(0x1300_0000, by, bits - 1),
            Shift::Ror | Shift::Rol => {
                let by = if op == Shift::Rol {
                    (bits - by) % bits
                } else {
                    by
                };
                field(0x1380_0000, 0, by) | r(a) << 16
            }
        };
        self.put(word);
    }

    /// Shifts by the low bits of `by`.
    pub fn shift_by(&mut self, op: Shift, size: Size, to: Reg, a: Reg, by: Reg) {
        let mut by = by;
        let op = match op {
            Shift::Shl => 0,
            Shift::Shr => 1,
            Shift::Sar => 2,
            Shift::Ror => 3,
            Shift::Rol => {
                self.three(0x4B00_0000, size, FAR, ZERO, by);
                by = FAR;
                3
            }
        };
        self.three(0x1AC0_2000 | op << 10, size, to, a, by);
    }

    /// Counts the zeros before the first bit.
    pub fn zeros(&mut self, size: Size, to: Reg, a: Reg) {
        self.put(0x5AC0_1000 | sf(size) | r(a) << 5 | r(to));
    }

    /// Turns the order of the bits.
    pub fn turned(&mut self, size: Size, to: Reg, a: Reg) {
        self.put(0x5AC0_0000 | sf(size) | r(a) << 5 | r(to));
    }

    /// An instruction on one or two vector registers, or three.
    pub fn neon(&mut self, op: Neon, to: Xmm, a: Xmm, b: Xmm) {
        self.put(op as u32 | v(b) << 16 | v(a) << 5 | v(to));
    }

    pub fn neon_one(&mut self, op: Neon, to: Xmm, a: Xmm) {
        self.put(op as u32 | v(a) << 5 | v(to));
    }

    /// The five bits that name lane `k`.
    fn lane(lane: Lane, k: u8) -> u32 {
        let log = lane as u32;
        (u32::from(k) << 1 | 1) << log << 16
    }

    /// Fills all lanes with `from`.
    pub fn splat(&mut self, lane: Lane, to: Xmm, from: Reg) {
        self.put(0x4E00_0C00 | Self::lane(lane, 0) | r(from) << 5 | v(to));
    }

    pub fn splat_lane(&mut self, lane: Lane, to: Xmm, from: Xmm, k: u8) {
        self.put(0x4E00_0400 | Self::lane(lane, k) | v(from) << 5 | v(to));
    }

    /// Lane `k` with zeros above it, or with its sign up to 32 bits.
    pub fn lane_to_int(&mut self, lane: Lane, signed: bool, to: Reg, from: Xmm, k: u8) {
        let op = match (signed, lane) {
            (true, _) => 0x0E00_2C00,
            (_, Lane::B8) => 0x4E00_3C00,
            _ => 0x0E00_3C00,
        };
        self.put(op | Self::lane(lane, k) | v(from) << 5 | r(to));
    }

    /// Copies lane `from` of `a` to lane `k` of `to`.
    pub fn lane_to_lane(&mut self, lane: Lane, to: Xmm, k: u8, a: Xmm, from: u8) {
        let from = u32::from(from) << (lane as u32) << 11;
        self.put(0x6E00_0400 | Self::lane(lane, k) | from | v(a) << 5 | v(to));
    }

    fn kind(float: Float) -> u32 {
        if float == Float::F64 {
            1 << 22
        } else {
            0
        }
    }

    /// An instruction from one scalar float to another.
    pub fn float_one(&mut self, op: u32, float: Float, to: Xmm, a: Xmm) {
        self.put(op | Self::kind(float) | v(a) << 5 | v(to));
    }

    pub fn from_int(&mut self, signed: bool, float: Float, size: Size, to: Xmm, a: Reg) {
        let op = if signed { 0x1E22_0000 } else { 0x1E23_0000 };
        self.put(op | sf(size) | Self::kind(float) | r(a) << 5 | v(to));
    }

    /// Cuts a float: the nearest number where it is out of range, and 0 for a NaN.
    pub fn to_int(&mut self, signed: bool, float: Float, size: Size, to: Reg, a: Xmm) {
        let op = if signed { 0x1E38_0000 } else { 0x1E39_0000 };
        self.put(op | sf(size) | Self::kind(float) | v(a) << 5 | r(to));
    }

    pub fn ret(&mut self) {
        self.put(0xD65F_03C0);
    }

    /// Stops the program: a place no run reaches.
    pub fn stop(&mut self) {
        self.put(0);
    }

    fn jump(&mut self, word: u32, field: Field, to: Label) {
        self.jumps.push((self.here(), to, field));
        let sum = self.sum;
        self.put(word);
        // The register a jump tests is not written.
        self.sum = sum;
    }
}

impl Target for Asm {
    const LOCALS: Locals = Locals {
        ints: &[
            Reg(8),
            Reg(9),
            Reg(10),
            Reg(11),
            Reg(12),
            Reg(13),
            Reg(14),
            Reg(19),
            Reg(20),
            Reg(21),
            Reg(22),
            Reg(23),
            Reg(24),
            Reg(25),
            Reg(26),
        ],
        floats: &[
            Xmm(18),
            Xmm(19),
            Xmm(20),
            Xmm(21),
            Xmm(22),
            Xmm(23),
            Xmm(24),
            Xmm(25),
            Xmm(8),
            Xmm(9),
            Xmm(10),
            Xmm(11),
            Xmm(12),
            Xmm(13),
            Xmm(14),
            Xmm(15),
        ],
        lost: (7, 8),
    };
    /// C's second to eighth, so a call of the host moves none of them.
    const ARGS: &'static [Reg] = &[Reg(1), Reg(2), Reg(3), Reg(4), Reg(5), Reg(6), Reg(7)];
    const RESULTS: &'static [Reg] = &[Reg(0), Reg(1), Reg(2), Reg(3), Reg(4), Reg(5)];
    const FLOAT_TEMPS: u8 = 8;
    const ROOM: Reg = ROOM;
    const FLOAT_ROOM: Xmm = super::FLOAT_ROOM;
    const MEMORY: Reg = Reg(28);
    const INSTANCE: Reg = Reg(27);
    const STACK: Reg = SP;
    /// A NaN sets the flags of both `lt` and `hs`.
    const FLOATS: [Test; 4] = [
        Test::Is(Cond::G),
        Test::Is(Cond::Ge),
        Test::Is(Cond::E),
        Test::Is(Cond::Ne),
    ];
    const FILL: u8 = 0;
    const ELF: (u16, u64, i64) = (183, 283, 0);
    /// The largest page a kernel for this processor uses.
    const FUSED: bool = true;
    const BOTH: bool = false;
    const PAGE: u64 = 1 << 16;

    fn temps(_: bool) -> (&'static [Reg], usize) {
        const TEMPS: [Reg; 8] = [
            Reg(0),
            Reg(1),
            Reg(2),
            Reg(3),
            Reg(4),
            Reg(5),
            Reg(6),
            Reg(7),
        ];
        (&TEMPS, 0)
    }

    fn code(&self) -> &[u8] {
        &self.code
    }

    fn finish(mut self) -> Result<(Vec<u8>, Vec<Reloc>), String> {
        for (at, l, field) in std::mem::take(&mut self.jumps) {
            let to = self.labels[l.0 as usize];
            assert!(to != UNBOUND, "a jump to a label with no place");
            let by = i64::from(to) - i64::from(at);
            let (bits, from) = match field {
                Field::Far => (26, 0),
                Field::Near => (19, 5),
                Field::Table => (21, 0),
            };
            let steps = if field == Field::Table { by } else { by >> 2 };
            if steps >= 1 << (bits - 1) || steps < -(1 << (bits - 1)) {
                return Err("a jump over more than a megabyte".into());
            }
            let steps = steps as u32 & ((1 << bits) - 1);
            let set = match field {
                Field::Table => (steps & 3) << 29 | (steps >> 2) << 5,
                _ => steps << from,
            };
            let at = at as usize;
            for (b, x) in self.code[at..at + 4].iter_mut().zip(set.to_le_bytes()) {
                *b |= x;
            }
        }
        for (at, start, l) in std::mem::take(&mut self.cells) {
            let to = self.labels[l.0 as usize];
            assert!(to != UNBOUND, "a table's label with no place");
            let at = at as usize;
            self.code[at..at + 4].copy_from_slice(&to.wrapping_sub(start).to_le_bytes());
        }
        Ok((self.code, self.relocs))
    }

    fn patch(field: &mut [u8], by: i64) -> bool {
        let steps = by >> 2;
        let near = (-(1 << 25)..1 << 25).contains(&steps);
        if near {
            let word = 0x9400_0000 | steps as u32 & 0x03FF_FFFF;
            field[..4].copy_from_slice(&word.to_le_bytes());
        }
        near
    }

    fn mov(&mut self, size: Size, to: Reg, from: Reg) {
        self.three(0x2A00_0000, size, to, ZERO, from);
    }

    fn mov_imm(&mut self, to: Reg, value: i64) {
        let n = value as u64;
        // Writing 32 bits clears the rest.
        let (size, parts) = if n >> 32 == 0 {
            (Size::B4, 2)
        } else {
            (Size::B8, 4)
        };
        let part = |n: u64, k: u32| (n >> (16 * k)) as u32 & 0xFFFF;
        let other = if parts == 2 { !n & 0xFFFF_FFFF } else { !n };
        let full = |n: u64| (0..parts).filter(|k| part(n, *k) != 0).count();
        let (inverse, from) = if full(other) < full(n) {
            (true, other)
        } else {
            (false, n)
        };
        if full(from) > 1 {
            if let Some(m) = mask(size, n) {
                return self.put(0x3200_0000 | sf(size) | m | r(ZERO) << 5 | r(to));
            }
        }
        let first = (0..parts).find(|k| part(from, *k) != 0).unwrap_or(0);
        let op = if inverse { 0x1280_0000 } else { 0x5280_0000 };
        let field = |k: u32, x: u32| k << 21 | x << 5 | r(to);
        self.put(op | sf(size) | field(first, part(from, first)));
        for k in first + 1..parts {
            if part(from, k) != 0 {
                self.put(0x7280_0000 | sf(size) | field(k, part(n, k)));
            }
        }
    }

    fn load(&mut self, size: Size, to: Reg, from: Mem) {
        match size {
            Size::B4 => self.access(0xB940_0000, 2, r(to), from),
            Size::B8 => self.access(0xF940_0000, 3, r(to), from),
        }
    }

    fn store(&mut self, size: Size, to: Mem, from: Reg) {
        match size {
            Size::B4 => self.access(0xB900_0000, 2, r(from), to),
            Size::B8 => self.access(0xF900_0000, 3, r(from), to),
        }
    }

    fn store_imm(&mut self, size: Size, to: Mem, value: i32) {
        if value == 0 {
            return self.store(size, to, ZERO);
        }
        let (op, log) = match size {
            Size::B4 => (0xB900_0000, 2),
            Size::B8 => (0xF900_0000, 3),
        };
        let mut place = self.place(to, log);
        if let Place::Index(b, WIDE, scaled) = place {
            // The value takes the register the distance is in.
            assert!(!scaled, "a distance counts bytes");
            self.three(0x0B20_6000, Size::B8, FAR, b, WIDE);
            self.sum = None;
            place = Place::Up(FAR, 0);
        }
        let value = match size {
            Size::B4 => i64::from(value as u32),
            Size::B8 => i64::from(value),
        };
        self.mov_imm(WIDE, value);
        self.access_at(op, r(WIDE), place);
    }

    fn load_narrow(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Mem) {
        let log = narrow as u32;
        let kind = match signed {
            None => 1,
            Some(Size::B8) => 2,
            // A word fills all of 32 bits, whatever its sign.
            Some(Size::B4) if narrow == Narrow::B4 => 1,
            Some(Size::B4) => 3,
        };
        self.access(0x3900_0000 | log << 30 | kind << 22, log, r(to), from);
    }

    fn extend(&mut self, signed: Option<Size>, narrow: Narrow, to: Reg, from: Reg) {
        let last = (8u32 << narrow as u32) - 1;
        let op = match signed {
            None => 0x5300_0000,
            Some(Size::B4) => 0x1300_0000,
            Some(Size::B8) => 0x9340_0000,
        };
        self.put(op | last << 10 | r(from) << 5 | r(to));
    }

    fn store_narrow(&mut self, narrow: Narrow, to: Mem, from: Reg) {
        let log = narrow as u32;
        self.access(0x3900_0000 | log << 30, log, r(from), to);
    }

    fn set(&mut self, t: Test, to: Reg) {
        let Test::Is(c) = t else {
            unreachable!("one condition tells whether two floats are equal")
        };
        // One more than 0 where the opposite does not hold.
        let word = 0x1A80_0400 | condition(c.inverse()) << 12;
        self.three(word, Size::B4, to, ZERO, ZERO);
    }

    fn choose(&mut self, cond: Cond, to: Reg, a: Reg, b: Reg) {
        self.csel(cond, Size::B8, to, a, b);
    }

    fn zero(&mut self, to: Reg) {
        self.mov_imm(to, 0);
    }

    fn compute(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Reg) {
        let op = match op {
            Alu::Add => 0x0B00_0000,
            Alu::Sub => 0x4B00_0000,
            Alu::And => 0x0A00_0000,
            Alu::Or => 0x2A00_0000,
            Alu::Xor => 0x4A00_0000,
            Alu::Cmp => 0x6B00_0000,
        };
        self.three(op, size, to, a, b);
    }

    fn compute_imm(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: i32) {
        let op_imm = match op {
            Alu::Add => return self.add_imm(size, to, a, b),
            Alu::Sub if b != i32::MIN => return self.add_imm(size, to, a, -b),
            Alu::And => 0x1200_0000,
            Alu::Or => 0x3200_0000,
            Alu::Xor => 0x5200_0000,
            Alu::Sub | Alu::Cmp => 0,
        };
        if op_imm != 0 {
            if let Some(m) = mask(size, i64::from(b) as u64) {
                return self.put(op_imm | sf(size) | m | r(a) << 5 | r(to));
            }
        }
        self.constant(size, b);
        self.compute(op, size, to, a, WIDE);
    }

    fn compute_mem(&mut self, op: Alu, size: Size, to: Reg, a: Reg, b: Mem) {
        self.load(size, WIDE, b);
        self.compute(op, size, to, a, WIDE);
    }

    fn subtract_from(&mut self, size: Size, to: Reg, a: i32, b: Reg) {
        let mut from = ZERO;
        if a != 0 {
            self.constant(size, a);
            from = WIDE;
        }
        self.compute(Alu::Sub, size, to, from, b);
    }

    fn multiply(&mut self, size: Size, to: Reg, a: Reg, b: Reg) {
        self.multiply_add(false, size, to, a, b, ZERO);
    }

    fn multiply_add(&mut self, sub: bool, size: Size, to: Reg, a: Reg, b: Reg, c: Reg) {
        self.three(
            0x1B00_0000 | u32::from(sub) << 15 | r(c) << 10,
            size,
            to,
            a,
            b,
        );
    }

    fn multiply_imm(&mut self, size: Size, to: Reg, a: Reg, b: i32) {
        if b > 0 && b & (b - 1) == 0 {
            return self.shift_imm(Shift::Shl, size, to, a, b.trailing_zeros() as u8);
        }
        let less = b.wrapping_sub(1);
        if b > 2 && less & (less - 1) == 0 {
            // `a + (a << k)`.
            let by = less.trailing_zeros() << 10;
            return self.three(0x0B00_0000 | by, size, to, a, a);
        }
        self.constant(size, b);
        self.multiply(size, to, a, WIDE);
    }

    fn scaled(&mut self, size: Size, to: Reg, base: Reg, index: Reg, by: u8) {
        self.three(0x0B00_0000 | u32::from(by) << 10, size, to, base, index);
    }

    fn compare(&mut self, size: Size, a: Reg, b: Reg) {
        self.compute(Alu::Cmp, size, ZERO, a, b);
    }

    fn compare_imm(&mut self, size: Size, a: Reg, b: i32) {
        let n = b.unsigned_abs();
        if Self::is_small(n) {
            let (shift, field) = if n < 1 << 12 {
                (0, n)
            } else {
                (1 << 22, n >> 12)
            };
            let op = if b < 0 { 0x3100_0000 } else { 0x7100_0000 };
            self.put(op | shift | sf(size) | field << 10 | r(a) << 5 | r(ZERO));
            if b == 0 {
                self.tested = Some((a, size, self.here()));
            }
            return;
        }
        self.constant(size, b);
        self.compare(size, a, WIDE);
    }

    fn compare_mem(&mut self, size: Size, a: Reg, b: Mem) {
        self.load(size, WIDE, b);
        self.compare(size, a, WIDE);
    }

    fn fmov(&mut self, to: Xmm, from: Xmm) {
        self.neon(Neon::Orr, to, from, from);
    }

    fn fzero(&mut self, to: Xmm) {
        self.put(0x6F00_E400 | v(to));
    }

    fn fload(&mut self, float: Float, to: Xmm, from: Mem) {
        match float {
            Float::F32 => self.access(0xBD40_0000, 2, v(to), from),
            Float::F64 => self.access(0xFD40_0000, 3, v(to), from),
        }
    }

    fn fstore(&mut self, float: Float, to: Mem, from: Xmm) {
        match float {
            Float::F32 => self.access(0xBD00_0000, 2, v(from), to),
            Float::F64 => self.access(0xFD00_0000, 3, v(from), to),
        }
    }

    fn vload(&mut self, to: Xmm, from: Mem) {
        self.access(0x3DC0_0000, 4, v(to), from);
    }

    fn vstore(&mut self, to: Mem, from: Xmm) {
        self.access(0x3D80_0000, 4, v(from), to);
    }

    fn float_compute(&mut self, op: FloatOp, float: Float, to: Xmm, a: Xmm, b: Xmm) {
        let op = match op {
            FloatOp::Mul => 0x1E20_0800,
            FloatOp::Div => 0x1E20_1800,
            FloatOp::Add => 0x1E20_2800,
            FloatOp::Sub => 0x1E20_3800,
            FloatOp::Max => 0x1E20_4800,
            FloatOp::Min => 0x1E20_5800,
            FloatOp::Sqrt => return self.sqrt(float, to, b),
        };
        self.put(op | Self::kind(float) | v(b) << 16 | v(a) << 5 | v(to));
    }

    fn sqrt(&mut self, float: Float, to: Xmm, from: Xmm) {
        self.float_one(0x1E21_C000, float, to, from);
    }

    fn round(&mut self, mode: Round, float: Float, to: Xmm, from: Xmm) {
        let op = match mode {
            Round::Nearest => 0x1E24_4000,
            Round::Up => 0x1E24_C000,
            Round::Down => 0x1E25_4000,
            Round::Zero => 0x1E25_C000,
        };
        self.float_one(op, float, to, from);
    }

    fn compare_floats(&mut self, float: Float, a: Xmm, b: Xmm) {
        self.put(0x1E20_2000 | Self::kind(float) | v(b) << 16 | v(a) << 5);
    }

    fn float_to_float(&mut self, of: Float, to: Xmm, from: Xmm) {
        let op = match of {
            Float::F32 => 0x1E22_C000,
            Float::F64 => 0x1E62_4000,
        };
        self.put(op | v(from) << 5 | v(to));
    }

    fn int_to_bits(&mut self, size: Size, to: Xmm, from: Reg) {
        let op = match size {
            Size::B4 => 0x1E27_0000,
            Size::B8 => 0x9E67_0000,
        };
        self.put(op | r(from) << 5 | v(to));
    }

    fn bits_to_int(&mut self, size: Size, to: Reg, from: Xmm) {
        let op = match size {
            Size::B4 => 0x1E26_0000,
            Size::B8 => 0x9E66_0000,
        };
        self.put(op | v(from) << 5 | r(to));
    }

    fn int_to_lane(&mut self, lane: Lane, to: Xmm, from: Reg, k: u8) {
        self.put(0x4E00_1C00 | Self::lane(lane, k) | r(from) << 5 | v(to));
    }

    fn label(&mut self) -> Label {
        self.labels.push(UNBOUND);
        Label(self.labels.len() as u32 - 1)
    }

    fn bind(&mut self, l: Label) {
        let mut here = self.here();
        self.tested = None;
        self.sum = None;
        self.bound.push(l);
        // A jump to the next instruction does nothing.
        if here >= 4 && self.jumps.last() == Some(&(here - 4, l, Field::Far)) {
            self.jumps.pop();
            let past = here;
            here -= 4;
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
        for (at, ..) in &mut self.jumps[m.jumps..] {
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
        self.jump(0x1400_0000, Field::Far, to);
    }

    fn jcc(&mut self, cond: Cond, to: Label) {
        if let (Some((a, size, at)), Cond::E | Cond::Ne) = (self.tested, cond) {
            if at == self.here() {
                self.code.truncate(at as usize - 4);
                let other = u32::from(cond == Cond::Ne) << 24;
                return self.jump(0x3400_0000 | sf(size) | other | r(a), Field::Near, to);
            }
        }
        self.jump(0x5400_0000 | condition(cond), Field::Near, to);
    }

    fn jump_table(&mut self, index: Reg, room: Reg, to: &[Label]) {
        let table = self.label();
        self.jump(0x1000_0000 | r(room), Field::Table, table);
        self.sum = None;
        let cell = Mem::at(room, 0).plus(index, 2);
        self.load_narrow(Some(Size::B8), Narrow::B4, index, cell);
        self.compute(Alu::Add, Size::B8, room, room, index);
        self.put(0xD61F_0000 | r(room) << 5);
        self.bind(table);
        let start = self.here();
        for &l in to {
            self.cells.push((self.here(), start, l));
            self.code.extend([0; 4]);
        }
    }

    fn call(&mut self, symbol: u32) {
        let at = self.here();
        self.relocs.push(Reloc { at, symbol });
        self.put(0x9400_0000);
        self.sum = None;
    }

    fn frame(f: &Frame) -> i32 {
        let words = f.saved.len() as i32 + i32::from(f.calls);
        // The stack pointer is a multiple of 16 always.
        (f.above + 16 * f.kept.len() as i32 + 8 * words + 15) & -16
    }

    fn first_argument(_: &Frame, size: i32) -> i32 {
        size
    }

    fn enter(&mut self, f: &Frame, size: i32) -> Vec<Step> {
        if size >= STACK_PAGE {
            let next = self.label();
            self.add_imm(Size::B8, FAR, SP, 0);
            self.mov_imm(WIDE, i64::from(size / STACK_PAGE));
            self.bind(next);
            self.add_imm(Size::B8, FAR, FAR, -STACK_PAGE);
            self.load(Size::B8, ZERO, Mem::at(FAR, 0));
            self.add_imm(Size::B8, WIDE, WIDE, -1);
            self.compare_imm(Size::B8, WIDE, 0);
            self.jcc(Cond::Ne, next);
        }
        if size > 0 {
            self.add_imm(Size::B8, SP, SP, -size);
        }
        self.around(f, false);
        Vec::new()
    }

    fn leave(&mut self, f: &Frame, size: i32) {
        self.around(f, true);
        if size > 0 {
            self.add_imm(Size::B8, SP, SP, size);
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
        let size = crate::func::size(ty);
        g.int_unary(ty, |a, to, from| {
            if last {
                a.turned(size, to, from);
            }
            a.zeros(size, to, if last { to } else { from });
        });
    }

    fn ones(g: &mut Gen<Self>, ty: ValType) {
        let (size, x) = (crate::func::size(ty), super::FLOAT_ROOM);
        g.int_unary(ty, |a, to, from| {
            a.int_to_bits(size, x, from);
            a.neon_one(Neon::Cnt8, x, x);
            a.neon_one(Neon::Addv8, x, x);
            a.bits_to_int(Size::B4, to, x);
        });
    }

    fn sign(g: &mut Gen<Self>, ty: ValType, clear: bool) {
        let op = if clear { 0x1E20_C000 } else { 0x1E21_4000 };
        g.float_unary(ty, |a, to, from| {
            a.float_one(op, crate::func::float(ty), to, from);
        });
    }

    fn float_from_int(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool) {
        let x = g.pop();
        let a = g.int(x);
        let to = g.float_result(None);
        let (float, size) = (crate::func::float(ty), crate::func::size(from));
        g.a.from_int(signed, float, size, to, a);
        g.free(a);
        g.push_float(to, ty);
    }

    fn cut(g: &mut Gen<Self>, from: ValType, ty: ValType, signed: bool) {
        let x = g.pop();
        let a = g.xmm(x);
        let to = g.result(None);
        let (float, size) = (crate::func::float(from), crate::func::size(ty));
        g.a.to_int(signed, float, size, to, a);
        g.free_float(a);
        g.push(to, ty);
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

    fn from_c(ty: &FuncType, symbol: u32, _: Abi) -> Result<Code, String> {
        runtime::from_c(ty, symbol)
    }

    fn from_words(ty: &FuncType, symbol: u32, _: Abi) -> Result<Code, String> {
        runtime::from_words(ty, symbol)
    }

    fn give_up(_: Abi) -> Code {
        runtime::give_up()
    }

    fn end(number: i64, symbol: u32, _: Abi) -> Code {
        runtime::end(number, symbol)
    }

    fn bytes(copy: bool) -> Code {
        if copy {
            runtime::copy()
        } else {
            runtime::fill()
        }
    }
}

impl Asm {
    /// Puts `b` in `x17`.
    fn constant(&mut self, size: Size, b: i32) {
        let b = match size {
            Size::B4 => i64::from(b as u32),
            Size::B8 => i64::from(b),
        };
        self.mov_imm(WIDE, b);
    }

    /// Saves the registers a function keeps, or loads them, two at a time where a pair
    /// reaches.
    fn around(&mut self, f: &Frame, load: bool) {
        let floats: Vec<u8> = f.kept.iter().map(|x| x.0).collect();
        let link = f.calls.then_some(LINK.0);
        let ints: Vec<u8> = f.saved.iter().map(|x| x.0).chain(link).collect();
        let mut at = f.above;
        for (regs, vector, unit) in [(floats, true, 16), (ints, false, 8)] {
            for two in regs.chunks(2) {
                let near = at % unit == 0 && at / unit + 1 < 64;
                if let ([a, b], true) = (two, near) {
                    self.pair(load, vector, *a, *b, SP, at);
                    at += 2 * unit;
                    continue;
                }
                for x in two {
                    let m = Mem::at(SP, at);
                    match (vector, load) {
                        (true, true) => self.vload(Xmm(*x), m),
                        (true, false) => self.vstore(m, Xmm(*x)),
                        (false, true) => self.load(Size::B8, Reg(*x), m),
                        (false, false) => self.store(Size::B8, m, Reg(*x)),
                    }
                    at += unit;
                }
            }
        }
    }
}
