//! Shifts and divisions. A division by 0 gives 0 here and the lowest number by -1 itself,
//! so both are looked for first.

use super::asm::{Asm, ZERO};
use super::ROOM;
use crate::divide;
use crate::func::{size, At, Gen, Helper, Value};
use crate::target::{Alu, Cond, Narrow, Reg, Shift, Size, Target};
use wasmparser::ValType;

impl Gen<'_, '_, Asm> {
    /// The two registers of `a op b`, and that of its result, which is written last.
    fn both(&mut self) -> (Reg, Reg) {
        let (y, x) = (self.pop(), self.pop());
        (self.int(x), self.int(y))
    }

    fn done_both(&mut self, a: Reg, b: Reg, to: Reg, ty: ValType) {
        self.done(a, to);
        self.done(b, to);
        self.push(to, ty);
    }

    pub fn shift(&mut self, op: Shift, ty: ValType) {
        let s = size(ty);
        if let Some(At::Const(c)) = self.stack.last().map(|v| v.at) {
            self.pop();
            let c = c as u8 & if s == Size::B4 { 31 } else { 63 };
            return self.int_unary(ty, |a, to, from| a.shift_imm(op, s, to, from, c));
        }
        let (a, b) = self.both();
        let to = self.result(Some(a));
        self.a.shift_by(op, s, to, a, b);
        self.done_both(a, b, to, ty);
    }

    pub fn divide(&mut self, ty: ValType, signed: bool, rest: bool) {
        let s = size(ty);
        let c = match self.stack.last().map(|v| v.at) {
            Some(At::Const(c)) if s == Size::B4 && signed => Some(i64::from(c as i32)),
            Some(At::Const(c)) => Some(c),
            _ => None,
        };
        let by_product = |c: &i64| if signed { !matches!(c, -1..=1) } else { *c > 0 };
        if let Some(c) = c.filter(by_product) {
            self.pop();
            let v = self.pop();
            return self.divide_by(v, c, ty, signed, rest);
        }
        let (a, b) = self.both();
        if c.is_none_or(|c| c == 0) {
            let l = self.trap(Helper::DivideByZero);
            self.a.compare_imm(s, b, 0);
            self.a.jcc(Cond::E, l);
        }
        if signed && !rest && c.is_none_or(|c| c == -1) {
            // Only the lowest number is less than 1 by an overflow.
            let past = self.a.label();
            let l = self.trap(Helper::Overflow);
            self.a.compare_imm(s, b, -1);
            self.a.jcc(Cond::Ne, past);
            self.a.compare_imm(s, a, 1);
            self.a.jcc(Cond::O, l);
            self.a.bind(past);
        }
        if rest {
            self.a.quotient(signed, s, ROOM, a, b);
            let to = self.result(Some(a));
            self.a.multiply_add(true, s, to, ROOM, b, a);
            return self.done_both(a, b, to, ty);
        }
        let to = self.result(Some(a));
        self.a.quotient(signed, s, to, a, b);
        self.done_both(a, b, to, ty);
    }

    /// Divides `v` by the constant `c`, which is not 0, nor -1 or 1 with a sign, without a
    /// division. An unsigned `c` is below 2^63.
    fn divide_by(&mut self, v: Value, c: i64, ty: ValType, signed: bool, rest: bool) {
        const LONG: Size = Size::B8;
        let s = size(ty);
        let half = s == Size::B4;
        let d = if signed { c.unsigned_abs() } else { c as u64 };
        let log = d.trailing_zeros() as u8;
        let a = self.int(v);
        if !signed && d.is_power_of_two() {
            let to = self.result(Some(a));
            if !rest {
                self.a.shift_imm(Shift::Shr, s, to, a, log);
            } else if d == 1 {
                self.a.mov_imm(to, 0);
            } else {
                // A run of ones is a constant of its own.
                self.a.mov_imm(ROOM, d as i64 - 1);
                self.a.compute(Alu::And, s, to, a, ROOM);
            }
            self.done(a, to);
            return self.push(to, ty);
        }
        // The number fills all 64 bits. It is read again only for the rest and the sign.
        let n = if half && signed {
            let n = self.alloc();
            self.a.extend(Some(LONG), Narrow::B4, n, a);
            n
        } else {
            a
        };
        let q = self.alloc();
        if d.is_power_of_two() {
            // A negative number rounds up: it takes `d - 1` more before the shift.
            let mut sign = n;
            if log > 1 {
                self.a.shift_imm(Shift::Sar, LONG, q, n, 63);
                sign = q;
            }
            self.a.shift_imm(Shift::Shr, LONG, q, sign, 64 - log);
            self.a.compute(Alu::Add, LONG, q, q, n);
            self.a.shift_imm(Shift::Sar, LONG, q, q, log);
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
            self.a.mov_imm(ROOM, m.by as i64);
            self.a.high(signed, q, n, ROOM);
            if signed {
                // The product took a factor of 2^63 and more as a negative one.
                if m.by >> 63 != 0 {
                    self.a.compute(Alu::Add, LONG, q, q, n);
                }
                if m.shift > 0 {
                    self.a.shift_imm(Shift::Sar, LONG, q, q, m.shift);
                }
                self.a.shift_imm(Shift::Shr, LONG, ROOM, n, 63);
                self.a.compute(Alu::Add, LONG, q, q, ROOM);
            } else if m.carries {
                // `(q + n) >> shift`, whose sum has 65 bits.
                self.a.compute(Alu::Sub, LONG, ROOM, n, q);
                self.a.shift_imm(Shift::Shr, LONG, ROOM, ROOM, 1);
                self.a.compute(Alu::Add, LONG, q, q, ROOM);
                if m.shift > 1 {
                    self.a.shift_imm(Shift::Shr, LONG, q, q, m.shift - 1);
                }
            } else if m.shift > 0 {
                self.a.shift_imm(Shift::Shr, LONG, q, q, m.shift);
            }
        }
        // The rest has the sign of the number, whatever the divisor's.
        if rest {
            self.a.mov_imm(ROOM, d as i64);
            self.a.multiply_add(true, s, q, q, ROOM, n);
        } else if signed && c < 0 {
            self.a.compute(Alu::Sub, s, q, ZERO, q);
        } else if half && signed {
            // The upper half is 0 again.
            self.a.mov(s, q, q);
        }
        if n != a {
            self.free(n);
        }
        self.free(a);
        self.push(q, ty);
    }
}
