//! The operations that take a sequence of their own here: shifts by `cl`, divisions in
//! `rax` and `rdx`, and conversions between floats and whole numbers.

use super::asm::{Asm, Bits, Unary};
use super::{FLOAT_ROOM, ROOM};
use crate::divide;
use crate::func::{float, size, At, Gen, Helper, Value};
use crate::target::{Alu, Cond, Float, FloatOp, Narrow, Reg, Shift, Size, Target};
use wasmparser::ValType;

impl Gen<'_, '_, Asm> {
    pub fn shift(&mut self, op: Shift, ty: ValType) {
        let (by, v) = (self.pop(), self.pop());
        let s = size(ty);
        if let At::Const(c) = by.at {
            let c = c as u8 & if ty == ValType::I32 { 31 } else { 63 };
            let a = self.int(v);
            let to = self.result(Some(a));
            if to != a {
                self.a.mov(s, to, a);
            }
            if c > 0 {
                self.a.shift_imm(op, s, to, c);
            }
            self.done(a, to);
            return self.push(to, ty);
        }
        // The count goes to `cl`, out of which the other operand moves first.
        let mut v = v;
        if v.at == At::Reg(Reg::Rcx) {
            let r = self.alloc();
            self.a.mov(Size::B8, r, Reg::Rcx);
            self.free(Reg::Rcx);
            v.at = At::Reg(r);
        }
        if by.at != At::Reg(Reg::Rcx) {
            self.claim(Reg::Rcx);
            self.read(by, Reg::Rcx);
            if let At::Reg(r) = by.at {
                self.free(r);
            }
        }
        let a = self.int(v);
        let to = self.result(Some(a));
        if to != a {
            self.a.mov(s, to, a);
        }
        self.a.shift_cl(op, s, to);
        self.done(a, to);
        self.free(Reg::Rcx);
        self.push(to, ty);
    }

    pub fn divide(&mut self, ty: ValType, signed: bool, rest: bool) {
        let (by, v) = (self.pop(), self.pop());
        let s = size(ty);
        let c = match by.at {
            At::Const(c) if ty == ValType::I32 && signed => Some(i64::from(c as i32)),
            At::Const(c) => Some(c),
            _ => None,
        };
        if let Some(c) = c.filter(|c| !signed && (*c as u64).is_power_of_two()) {
            let mask = c.wrapping_sub(1);
            let a = self.int(v);
            let to = self.result(Some(a));
            if rest && i32::try_from(mask).is_err() {
                self.a.mov_imm(ROOM, mask);
                if to != a {
                    self.a.mov(s, to, a);
                }
                self.a.alu(Alu::And, s, to, ROOM);
            } else {
                if to != a {
                    self.a.mov(s, to, a);
                }
                if rest {
                    self.a.alu_imm(Alu::And, s, to, mask as i32);
                } else if c != 1 {
                    self.a
                        .shift_imm(Shift::Shr, s, to, c.trailing_zeros() as u8);
                }
            }
            self.done(a, to);
            return self.push(to, ty);
        }
        let by_product = |c: &i64| if signed { !matches!(c, -1..=1) } else { *c > 1 };
        if let Some(c) = c.filter(by_product) {
            return self.divide_by(v, c, ty, signed, rest);
        }
        // The divisor stays out of `rax` and `rdx`.
        let b = match by.at {
            At::Reg(Reg::Rax | Reg::Rdx) | At::Const(_) | At::Slot(_) => {
                self.read(by, ROOM);
                if let At::Reg(r) = by.at {
                    self.free(r);
                }
                ROOM
            }
            _ => {
                let r = self.int(by);
                if matches!(r, Reg::Rax | Reg::Rdx) {
                    self.a.mov(Size::B8, ROOM, r);
                    self.free(r);
                    ROOM
                } else {
                    r
                }
            }
        };
        if v.at != At::Reg(Reg::Rax) {
            self.claim(Reg::Rax);
            self.read(v, Reg::Rax);
            if let At::Reg(r) = v.at {
                self.free(r);
            }
        }
        self.claim(Reg::Rdx);
        if c.is_none_or(|c| c == 0) {
            let l = self.trap(Helper::DivideByZero);
            self.a.test(s, b, b);
            self.a.jcc(Cond::E, l);
        }
        let past = self.a.label();
        if c.is_none() && ty != ValType::I32 {
            // Two numbers of 32 bits divide in a fraction of the time of 64.
            let wide = self.a.label();
            self.a.mov(Size::B8, Reg::Rdx, Reg::Rax);
            self.a.alu(Alu::Or, Size::B8, Reg::Rdx, b);
            self.a.shift_imm(Shift::Shr, Size::B8, Reg::Rdx, 32);
            self.a.jcc(Cond::Ne, wide);
            self.a.unary(Unary::Div, Size::B4, b);
            self.a.jmp(past);
            self.a.bind(wide);
        }
        if signed {
            if c.is_none_or(|c| c == -1) {
                let usual = self.a.label();
                self.a.alu_imm(Alu::Cmp, s, b, -1);
                self.a.jcc(Cond::Ne, usual);
                if rest {
                    self.a.mov_imm(Reg::Rdx, 0);
                } else {
                    let l = self.trap(Helper::Overflow);
                    self.a.unary(Unary::Neg, s, Reg::Rax);
                    self.a.jcc(Cond::O, l);
                }
                self.a.jmp(past);
                self.a.bind(usual);
            }
            self.a.sign_to_rdx(s);
            self.a.unary(Unary::Idiv, s, b);
        } else {
            self.a.alu(Alu::Xor, Size::B4, Reg::Rdx, Reg::Rdx);
            self.a.unary(Unary::Div, s, b);
        }
        self.a.bind(past);
        self.free(b);
        let (to, other) = if rest {
            (Reg::Rdx, Reg::Rax)
        } else {
            (Reg::Rax, Reg::Rdx)
        };
        self.free(other);
        self.push(to, ty);
    }

    /// Divides `v` by the constant `c`, which is not -1, 0 or 1, without a division. An
    /// unsigned `c` is below 2^63 and no power of 2.
    fn divide_by(&mut self, v: Value, c: i64, ty: ValType, signed: bool, rest: bool) {
        let s = size(ty);
        let half = ty == ValType::I32;
        // The number stays out of `rax` and `rdx`, and fills all 64 bits.
        let mut n = self.int(v);
        if half || matches!(n, Reg::Rax | Reg::Rdx) {
            let sign = (half && signed).then_some(Size::B8);
            if half {
                self.a.extend(sign, Narrow::B4, ROOM, n);
            } else {
                self.a.mov(Size::B8, ROOM, n);
            }
            self.free(n);
            n = ROOM;
        }
        self.claim(Reg::Rax);
        self.claim(Reg::Rdx);
        let (x, q) = (Reg::Rax, Reg::Rdx);
        let d = if signed { c.unsigned_abs() } else { c as u64 };
        if d.is_power_of_two() {
            // A negative number rounds up: it takes `d - 1` more before the shift.
            let k = d.trailing_zeros() as u8;
            self.a.mov(Size::B8, q, n);
            if k > 1 {
                self.a.shift_imm(Shift::Sar, Size::B8, q, 63);
            }
            self.a.shift_imm(Shift::Shr, Size::B8, q, 64 - k);
            self.a.alu(Alu::Add, Size::B8, q, n);
            self.a.shift_imm(Shift::Sar, Size::B8, q, k);
        } else {
            let m = match (half, signed) {
                (true, _) => divide::Magic {
                    by: divide::half(d as u32),
                    carries: false,
                    shift: 0,
                },
                (_, true) => divide::signed(d),
                (_, false) => divide::unsigned(d),
            };
            self.a.mov_imm(x, m.by as i64);
            let op = if signed { Unary::Imul } else { Unary::Mul };
            self.a.unary(op, Size::B8, n);
            if signed {
                // The product took a factor of 2^63 and more as a negative one.
                if m.by >> 63 != 0 {
                    self.a.alu(Alu::Add, Size::B8, q, n);
                }
                if m.shift > 0 {
                    self.a.shift_imm(Shift::Sar, Size::B8, q, m.shift);
                }
                self.a.mov(Size::B8, x, n);
                self.a.shift_imm(Shift::Shr, Size::B8, x, 63);
                self.a.alu(Alu::Add, Size::B8, q, x);
            } else if m.carries {
                // `(q + n) >> shift`, whose sum has 65 bits.
                self.a.mov(Size::B8, x, n);
                self.a.alu(Alu::Sub, Size::B8, x, q);
                self.a.shift_imm(Shift::Shr, Size::B8, x, 1);
                self.a.alu(Alu::Add, Size::B8, q, x);
                if m.shift > 1 {
                    self.a.shift_imm(Shift::Shr, Size::B8, q, m.shift - 1);
                }
            } else if m.shift > 0 {
                self.a.shift_imm(Shift::Shr, Size::B8, q, m.shift);
            }
        }
        // The rest has the sign of the number, whatever the divisor's.
        if rest {
            if d.is_power_of_two() {
                self.a
                    .shift_imm(Shift::Shl, Size::B8, q, d.trailing_zeros() as u8);
            } else if let Ok(d) = i32::try_from(d) {
                self.a.imul_imm(s, q, q, d);
            } else {
                self.a.mov_imm(x, d as i64);
                self.a.imul(s, q, x);
            }
            self.a.mov(s, x, n);
            self.a.alu(Alu::Sub, s, x, q);
        } else if signed && c < 0 {
            self.a.unary(Unary::Neg, s, q);
        } else if half && signed {
            // The upper half is 0 again.
            self.a.mov(s, q, q);
        }
        self.free(n);
        let (to, other) = if rest { (x, q) } else { (q, x) };
        self.free(other);
        self.push(to, ty);
    }

    /// Changes the sign bit, or clears it.
    pub fn sign(&mut self, ty: ValType, clear: bool) {
        let mask = match (ty == ValType::F32, clear) {
            (true, false) => 1 << 31,
            (true, true) => (1 << 31) - 1,
            (false, false) => i64::MIN,
            (false, true) => i64::MAX,
        };
        self.float_unary(ty, |a, to, from| {
            a.mov_imm(ROOM, mask);
            a.int_to_bits(Size::B8, FLOAT_ROOM, ROOM);
            if to != from {
                a.fmov(to, from);
            }
            if clear {
                a.fand(to, FLOAT_ROOM);
            } else {
                a.fxor(to, FLOAT_ROOM);
            }
        });
    }

    /// The position of the first or the last bit. `r11` gives the answer for 0.
    pub fn scan(&mut self, op: Bits, ty: ValType) {
        let s = size(ty);
        let n: i32 = if s == Size::B4 { 32 } else { 64 };
        self.int_unary(ty, |a, to, from| {
            let none = if op == Bits::Bsr { 2 * n - 1 } else { n };
            a.mov_imm(ROOM, i64::from(none));
            a.bits(op, s, to, from);
            a.cmov(Cond::E, s, to, ROOM);
            if op == Bits::Bsr {
                a.alu_imm(Alu::Xor, s, to, n - 1);
            }
        });
    }

    pub fn float_from_int(&mut self, from: ValType, ty: ValType, signed: bool) {
        let v = self.pop();
        let r = self.int(v);
        let to = self.float_result(None);
        self.a.fzero(to);
        let f = float(ty);
        if signed {
            self.a.int_to_float(f, size(from), to, r);
        } else if from == ValType::I32 {
            self.a.int_to_float(f, Size::B8, to, r);
        } else {
            // Past the signed numbers: half of it, with the lost bit kept for the
            // rounding, and then twice that.
            let t = self.alloc();
            let (large, past) = (self.a.label(), self.a.label());
            self.a.test(Size::B8, r, r);
            self.a.jcc(Cond::S, large);
            self.a.int_to_float(f, Size::B8, to, r);
            self.a.jmp(past);
            self.a.bind(large);
            self.a.mov(Size::B8, ROOM, r);
            self.a.shift_imm(Shift::Shr, Size::B8, ROOM, 1);
            self.a.mov(Size::B8, t, r);
            self.a.alu_imm(Alu::And, Size::B8, t, 1);
            self.a.alu(Alu::Or, Size::B8, ROOM, t);
            self.a.int_to_float(f, Size::B8, to, ROOM);
            self.a.float(FloatOp::Add, f, to, to);
            self.a.bind(past);
            self.free(t);
        }
        self.free(r);
        self.push_float(to, ty);
    }

    /// A float cut to a signed whole number: the nearest one where it is out of range,
    /// and 0 for a NaN.
    pub fn cut(&mut self, from: ValType, ty: ValType) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.result(None);
        let (f, s) = (float(from), size(ty));
        let past = self.a.label();
        let number = self.a.label();
        self.a.float_to_int(f, s, to, x);
        // Only the lowest number, the answer to everything else, overflows here.
        self.a.alu_imm(Alu::Cmp, s, to, 1);
        self.a.jcc(Cond::No, past);
        self.a.fcmp(f, x, x);
        self.a.jcc(Cond::Np, number);
        self.a.mov_imm(to, 0);
        self.a.jmp(past);
        self.a.bind(number);
        self.a.fzero(FLOAT_ROOM);
        self.a.fcmp(f, x, FLOAT_ROOM);
        self.a.jcc(Cond::B, past);
        let most = if s == Size::B4 {
            i64::from(i32::MAX)
        } else {
            i64::MAX
        };
        self.a.mov_imm(to, most);
        self.a.bind(past);
        self.free_float(x);
        self.push(to, ty);
    }

    /// A float cut to 64 bits without a sign.
    pub fn cut_unsigned(&mut self, from: ValType) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.result(None);
        let f = float(from);
        let (some, large, past) = (self.a.label(), self.a.label(), self.a.label());
        self.a.fzero(FLOAT_ROOM);
        self.a.fcmp(f, x, FLOAT_ROOM);
        self.a.jcc(Cond::A, some);
        self.a.mov_imm(to, 0);
        self.a.jmp(past);
        self.a.bind(some);
        let edge = if f == Float::F32 {
            i64::from(((1u64 << 63) as f32).to_bits())
        } else {
            ((1u64 << 63) as f64).to_bits() as i64
        };
        self.a.mov_imm(ROOM, edge);
        self.a.int_to_bits(Size::B8, FLOAT_ROOM, ROOM);
        self.a.fcmp(f, x, FLOAT_ROOM);
        self.a.jcc(Cond::Ae, large);
        self.a.float_to_int(f, Size::B8, to, x);
        self.a.jmp(past);
        self.a.bind(large);
        let t = self.alloc_float();
        self.a.fmov(t, x);
        self.a.float(FloatOp::Sub, f, t, FLOAT_ROOM);
        self.a.float_to_int(f, Size::B8, to, t);
        self.free_float(t);
        // The lowest number says that it is past 2^64.
        self.a.mov_imm(ROOM, i64::MIN);
        self.a.alu(Alu::Xor, Size::B8, ROOM, to);
        self.a.mov(Size::B8, to, ROOM);
        self.a.jcc(Cond::Ne, past);
        self.a.mov_imm(to, -1);
        self.a.bind(past);
        self.free_float(x);
        self.push(to, ValType::I64);
    }
}
