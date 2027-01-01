//! The operations on vectors of 16 bytes.
//!
//! What SSE4.2 lacks is a short sequence here: comparisons without a sign, products of
//! 64 bits, and the smaller of two floats as WebAssembly defines it, which keeps a NaN
//! and puts -0 below 0.

use super::asm::Asm;
use super::packed::Packed::{self, *};
use super::FLOAT_ROOM;
use crate::func::{At, Gen, Test, Value};
use crate::homes::Home;
use crate::target::{Cond, Lane, Narrow, Reg, Shift, Size, Target, Xmm};
use wasmparser::{Operator, ValType};

const V: ValType = ValType::V128;
/// The comparisons of `cmpps`, by their number.
const EQUAL: u8 = 0;
const LESS: u8 = 1;
const LESS_OR_EQUAL: u8 = 2;
const NO_ORDER: u8 = 3;
const DIFFERENT: u8 = 4;

impl Gen<'_, '_, Asm> {
    /// The two operands, and the register of the result, which holds the first.
    fn two(&mut self, swaps: bool) -> (Xmm, Xmm) {
        let (y, x) = (self.pop(), self.pop());
        let (mut a, mut b) = (self.xmm(x), self.xmm(y));
        let home = |x: Xmm| x.0 >= Asm::FLOAT_TEMPS;
        if swaps && self.hint != Home::Float(a) && (home(a) || self.hint == Home::Float(b)) {
            std::mem::swap(&mut a, &mut b);
        }
        if self.hint == Home::Float(b) && a != b {
            self.hint = Home::None;
        }
        let to = self.float_result(Some(a));
        if to != a {
            self.a.movaps(to, a);
            self.done_float(a, to);
        }
        (to, b)
    }

    fn finish_two(&mut self, to: Xmm, b: Xmm) {
        self.done_float(b, to);
        self.push_float(to, V);
    }

    fn lanes(&mut self, op: Packed) {
        let ordered = matches!(
            op,
            Psubb
                | Psubw
                | Psubd
                | Psubq
                | Subps
                | Subpd
                | Divps
                | Divpd
                | Packsswb
                | Packssdw
                | Packuswb
                | Packusdw
                | Pcmpgtb
                | Pcmpgtw
                | Pcmpgtd
                | Pcmpgtq
        );
        let (to, b) = self.two(!ordered);
        self.a.packed(op, to, b);
        self.finish_two(to, b);
    }

    fn swap(&mut self) {
        let n = self.stack.len();
        self.stack.swap(n - 1, n - 2);
    }

    fn ones(&mut self) -> Xmm {
        self.a.packed(Pcmpeqd, FLOAT_ROOM, FLOAT_ROOM);
        FLOAT_ROOM
    }

    fn not(&mut self) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.float_result(Some(x));
        if to != x {
            self.a.movaps(to, x);
            self.done_float(x, to);
        }
        let ones = self.ones();
        self.a.packed(Pxor, to, ones);
        self.push_float(to, V);
    }

    /// Where the result of an operation with a following step goes: not to the home the
    /// last step writes.
    fn first(&mut self, step: impl FnOnce(&mut Self)) {
        let hint = std::mem::replace(&mut self.hint, Home::None);
        step(self);
        self.hint = hint;
    }

    /// Whether `x > y` without a sign, or `x >= y`: `x` is then no smaller, or not the
    /// smaller one.
    fn unsigned(&mut self, or_equal: bool, least: Packed, most: Packed, equal: Packed) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        self.a.movaps(FLOAT_ROOM, a);
        let op = if or_equal { most } else { least };
        self.a.packed(op, FLOAT_ROOM, b);
        self.a.packed(equal, FLOAT_ROOM, a);
        self.free_float(b);
        let to = self.float_result(Some(a));
        self.a.movaps(to, FLOAT_ROOM);
        self.done_float(a, to);
        self.push_float(to, V);
        if !or_equal {
            self.not();
        }
    }

    fn floats(&mut self, op: Packed, by: u8, swap: bool) {
        if swap {
            self.swap();
        }
        let (to, b) = self.two(false);
        self.a.packed_by(op, to, b, by);
        self.finish_two(to, b);
    }

    fn one(&mut self, write: impl FnOnce(&mut Self, Xmm, Xmm)) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.float_result(Some(x));
        write(self, to, x);
        self.done_float(x, to);
        self.push_float(to, V);
    }

    fn each(&mut self, op: Packed) {
        self.one(|g, to, x| g.a.packed(op, to, x));
    }

    fn round_lanes(&mut self, op: Packed, by: u8) {
        self.one(|g, to, x| g.a.packed_by(op, to, x, by));
    }

    /// `0 - x`.
    fn negate(&mut self, op: Packed) {
        self.one(|g, to, x| {
            g.a.fxor(FLOAT_ROOM, FLOAT_ROOM);
            g.a.packed(op, FLOAT_ROOM, x);
            g.a.movaps(to, FLOAT_ROOM);
        });
    }

    /// Changes the sign bits of the floats, or clears them.
    fn signs(&mut self, lane: Size, clear: bool) {
        self.one(|g, to, x| {
            let ones = g.ones();
            let (op, by) = if clear {
                (Shift::Shr, 1)
            } else {
                (Shift::Shl, if lane == Size::B4 { 31 } else { 63 })
            };
            g.a.shift_lanes(op, lane, ones, by);
            if to != x {
                g.a.movaps(to, x);
            }
            g.a.packed(if clear { Pand } else { Pxor }, to, ones);
        });
    }

    /// The smaller or the larger of each pair of floats. The instruction gives its second
    /// operand for a NaN or two zeros, so it is asked both ways round.
    fn extreme(&mut self, least: bool, lane: Size) {
        let single = lane == Size::B4;
        let pick = |s: Packed, d: Packed| if single { s } else { d };
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        let t = self.alloc_float();
        let r = FLOAT_ROOM;
        let op = match least {
            true => pick(Minps, Minpd),
            false => pick(Maxps, Maxpd),
        };
        let unordered = pick(Cmpps, Cmppd);
        self.a.movaps(t, a);
        self.a.packed(op, t, b);
        self.a.movaps(r, b);
        self.a.packed(op, r, a);
        self.free_float(a);
        self.free_float(b);
        if least {
            // A set bit of either is right: the sign of a zero, or a NaN.
            self.a.packed(Por, t, r);
            self.a.movaps(r, t);
            self.a.packed_by(unordered, r, t, NO_ORDER);
            self.a.packed(Por, t, r);
        } else {
            // Taking the difference off again clears the sign of a zero only one has.
            self.a.packed(Pxor, r, t);
            self.a.packed(Por, t, r);
            self.a.packed(pick(Subps, Subpd), t, r);
            self.a.packed_by(unordered, r, t, NO_ORDER);
        }
        // A NaN keeps only the bits every NaN has.
        self.a
            .shift_lanes(Shift::Shr, lane, r, if single { 10 } else { 13 });
        self.a.packed(Pandn, r, t);
        self.free_float(t);
        let to = self.float_result(None);
        self.a.movaps(to, r);
        self.push_float(to, V);
    }

    /// The low half of the lanes, or the high one, each as a lane twice as wide.
    fn extend_lanes(&mut self, op: Packed, high: bool) {
        self.one(|g, to, x| {
            if high {
                g.a.packed_by(Pshufd, FLOAT_ROOM, x, 0xEE);
                g.a.packed(op, to, FLOAT_ROOM);
            } else {
                g.a.packed(op, to, x);
            }
        });
    }

    fn extend_and_multiply(&mut self, op: Packed, times: Packed, high: bool) {
        self.first(|g| {
            g.extend_lanes(op, high);
            g.swap();
            g.extend_lanes(op, high);
        });
        self.lanes(times);
    }

    fn multiply_wide(&mut self) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        let (t, r) = (self.alloc_float(), FLOAT_ROOM);
        // The two products that reach the upper half, and the lower one.
        self.a.movaps(r, a);
        self.a.shift_lanes(Shift::Shr, Size::B8, r, 32);
        self.a.packed(Pmuludq, r, b);
        self.a.movaps(t, b);
        self.a.shift_lanes(Shift::Shr, Size::B8, t, 32);
        self.a.packed(Pmuludq, t, a);
        self.a.packed(Paddq, r, t);
        self.a.shift_lanes(Shift::Shl, Size::B8, r, 32);
        self.a.movaps(t, a);
        self.a.packed(Pmuludq, t, b);
        self.a.packed(Paddq, r, t);
        for x in [a, b, t] {
            self.free_float(x);
        }
        let to = self.float_result(None);
        self.a.movaps(to, r);
        self.push_float(to, V);
    }

    fn all_true(&mut self, equal: Packed) {
        let v = self.pop();
        let x = self.xmm(v);
        self.a.fxor(FLOAT_ROOM, FLOAT_ROOM);
        self.a.packed(equal, FLOAT_ROOM, x);
        self.a.packed(Ptest, FLOAT_ROOM, FLOAT_ROOM);
        self.free_float(x);
        self.push_flags(Test::Is(Cond::E));
    }

    fn any_true(&mut self) {
        let v = self.pop();
        let x = self.xmm(v);
        self.a.packed(Ptest, x, x);
        self.free_float(x);
        self.push_flags(Test::Is(Cond::Ne));
    }

    /// The bits of the first where the mask is set, of the second elsewhere.
    fn choose(&mut self) {
        let (m, y, x) = (self.pop(), self.pop(), self.pop());
        let (mask, b, a) = (self.xmm(m), self.xmm(y), self.xmm(x));
        self.a.movaps(FLOAT_ROOM, a);
        self.a.packed(Pxor, FLOAT_ROOM, b);
        self.a.packed(Pand, FLOAT_ROOM, mask);
        self.a.packed(Pxor, FLOAT_ROOM, b);
        for x in [mask, a, b] {
            self.free_float(x);
        }
        let to = self.float_result(None);
        self.a.movaps(to, FLOAT_ROOM);
        self.push_float(to, V);
    }

    fn shuffle(&mut self, lanes: &[u8; 16]) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        let (t, m) = (self.alloc_float(), self.alloc_float());
        // A lane of the other operand becomes 0, so the two halves join.
        let part = |first: u8| {
            let mut mask = [0x80; 16];
            for (to, from) in mask.iter_mut().zip(lanes) {
                if from & 16 == first {
                    *to = from & 15;
                }
            }
            u128::from_le_bytes(mask)
        };
        let mask = |g: &mut Self, first: u8| {
            let v = Value {
                at: At::Wide(part(first)),
                ty: V,
            };
            g.read_float(v, m);
        };
        self.a.movaps(t, a);
        mask(self, 0);
        self.a.packed(Pshufb, t, m);
        self.a.movaps(FLOAT_ROOM, b);
        mask(self, 16);
        self.a.packed(Pshufb, FLOAT_ROOM, m);
        self.a.packed(Por, FLOAT_ROOM, t);
        for x in [a, b, t, m] {
            self.free_float(x);
        }
        let to = self.float_result(None);
        self.a.movaps(to, FLOAT_ROOM);
        self.push_float(to, V);
    }

    fn splat(&mut self, lane: Lane) {
        let v = self.pop();
        let r = self.int(v);
        let to = self.float_result(None);
        let size = if lane == Lane::B8 { Size::B8 } else { Size::B4 };
        self.a.int_to_bits(size, to, r);
        match lane {
            Lane::B1 => {
                self.a.fxor(FLOAT_ROOM, FLOAT_ROOM);
                self.a.packed(Pshufb, to, FLOAT_ROOM);
            }
            Lane::B2 => {
                self.a.packed_by(Pshuflw, to, to, 0);
                self.a.packed_by(Pshufd, to, to, 0);
            }
            Lane::B4 => self.a.packed_by(Pshufd, to, to, 0),
            Lane::B8 => self.a.packed_by(Pshufd, to, to, 0x44),
        }
        self.free(r);
        self.push_float(to, V);
    }

    /// The lanes `by` names, 32 bits each, of a float or a vector.
    fn pick(&mut self, by: u8, ty: ValType) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.float_result(Some(x));
        self.a.packed_by(Pshufd, to, x, by);
        self.done_float(x, to);
        self.push_float(to, ty);
    }

    fn take(&mut self, lane: Lane, k: u8, signed: Option<Narrow>) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.result(None);
        self.a.lane_to_int(lane, to, x, k);
        if let Some(n) = signed {
            self.a.extend(Some(Size::B4), n, to, to);
        }
        self.free_float(x);
        let ty = if lane == Lane::B8 {
            ValType::I64
        } else {
            ValType::I32
        };
        self.push(to, ty);
    }

    fn put(&mut self, lane: Lane, k: u8) {
        let v = self.pop();
        let r: Reg = self.int(v);
        self.one(|g, to, x| {
            if to != x {
                g.a.movaps(to, x);
            }
            g.a.int_to_lane(lane, to, r, k);
        });
        self.free(r);
    }

    fn put_float(&mut self, op: Packed, by: Option<u8>) {
        let (to, b) = self.two(false);
        match by {
            Some(by) => self.a.packed_by(op, to, b, by),
            None => self.a.packed(op, to, b),
        }
        self.finish_two(to, b);
    }

    pub(crate) fn vector_op(&mut self, op: &Operator) -> Result<(), String> {
        use Operator as O;
        use Size::{B4, B8};
        // `x < y` is `y > x`.
        if matches!(
            op,
            O::I8x16LtS
                | O::I16x8LtS
                | O::I32x4LtS
                | O::I64x2LtS
                | O::I8x16GeS
                | O::I16x8GeS
                | O::I32x4GeS
                | O::I64x2GeS
                | O::I8x16LtU
                | O::I16x8LtU
                | O::I32x4LtU
                | O::I8x16LeU
                | O::I16x8LeU
                | O::I32x4LeU
        ) {
            self.swap();
        }
        match op {
            O::I8x16Add => self.lanes(Paddb),
            O::I16x8Add => self.lanes(Paddw),
            O::I32x4Add => self.lanes(Paddd),
            O::I64x2Add => self.lanes(Paddq),
            O::I8x16Sub => self.lanes(Psubb),
            O::I16x8Sub => self.lanes(Psubw),
            O::I32x4Sub => self.lanes(Psubd),
            O::I64x2Sub => self.lanes(Psubq),
            O::I16x8Mul => self.lanes(Pmullw),
            O::I32x4Mul => self.lanes(Pmulld),
            O::I64x2Mul => self.multiply_wide(),
            O::I8x16Neg => self.negate(Psubb),
            O::I16x8Neg => self.negate(Psubw),
            O::I32x4Neg => self.negate(Psubd),
            O::I64x2Neg => self.negate(Psubq),
            O::I8x16MinS => self.lanes(Pminsb),
            O::I16x8MinS => self.lanes(Pminsw),
            O::I32x4MinS => self.lanes(Pminsd),
            O::I8x16MinU => self.lanes(Pminub),
            O::I16x8MinU => self.lanes(Pminuw),
            O::I32x4MinU => self.lanes(Pminud),
            O::I8x16MaxS => self.lanes(Pmaxsb),
            O::I16x8MaxS => self.lanes(Pmaxsw),
            O::I32x4MaxS => self.lanes(Pmaxsd),
            O::I8x16MaxU => self.lanes(Pmaxub),
            O::I16x8MaxU => self.lanes(Pmaxuw),
            O::I32x4MaxU => self.lanes(Pmaxud),

            O::I8x16Eq => self.lanes(Pcmpeqb),
            O::I16x8Eq => self.lanes(Pcmpeqw),
            O::I32x4Eq => self.lanes(Pcmpeqd),
            O::I64x2Eq => self.lanes(Pcmpeqq),
            O::I8x16GtS | O::I8x16LtS => self.lanes(Pcmpgtb),
            O::I16x8GtS | O::I16x8LtS => self.lanes(Pcmpgtw),
            O::I32x4GtS | O::I32x4LtS => self.lanes(Pcmpgtd),
            O::I64x2GtS | O::I64x2LtS => self.lanes(Pcmpgtq),
            O::I8x16Ne => self.unlike(Pcmpeqb),
            O::I16x8Ne => self.unlike(Pcmpeqw),
            O::I32x4Ne => self.unlike(Pcmpeqd),
            O::I64x2Ne => self.unlike(Pcmpeqq),
            O::I8x16LeS | O::I8x16GeS => self.unlike(Pcmpgtb),
            O::I16x8LeS | O::I16x8GeS => self.unlike(Pcmpgtw),
            O::I32x4LeS | O::I32x4GeS => self.unlike(Pcmpgtd),
            O::I64x2LeS | O::I64x2GeS => self.unlike(Pcmpgtq),
            O::I8x16GtU | O::I8x16LtU => self.unsigned(false, Pminub, Pmaxub, Pcmpeqb),
            O::I16x8GtU | O::I16x8LtU => self.unsigned(false, Pminuw, Pmaxuw, Pcmpeqw),
            O::I32x4GtU | O::I32x4LtU => self.unsigned(false, Pminud, Pmaxud, Pcmpeqd),
            O::I8x16GeU | O::I8x16LeU => self.unsigned(true, Pminub, Pmaxub, Pcmpeqb),
            O::I16x8GeU | O::I16x8LeU => self.unsigned(true, Pminuw, Pmaxuw, Pcmpeqw),
            O::I32x4GeU | O::I32x4LeU => self.unsigned(true, Pminud, Pmaxud, Pcmpeqd),

            O::I16x8ExtendLowI8x16S => self.extend_lanes(Pmovsxbw, false),
            O::I16x8ExtendHighI8x16S => self.extend_lanes(Pmovsxbw, true),
            O::I32x4ExtendLowI16x8S => self.extend_lanes(Pmovsxwd, false),
            O::I32x4ExtendHighI16x8S => self.extend_lanes(Pmovsxwd, true),
            O::I64x2ExtendLowI32x4S => self.extend_lanes(Pmovsxdq, false),
            O::I64x2ExtendHighI32x4S => self.extend_lanes(Pmovsxdq, true),
            O::I16x8ExtendLowI8x16U => self.extend_lanes(Pmovzxbw, false),
            O::I16x8ExtendHighI8x16U => self.extend_lanes(Pmovzxbw, true),
            O::I32x4ExtendLowI16x8U => self.extend_lanes(Pmovzxwd, false),
            O::I32x4ExtendHighI16x8U => self.extend_lanes(Pmovzxwd, true),
            O::I64x2ExtendLowI32x4U => self.extend_lanes(Pmovzxdq, false),
            O::I64x2ExtendHighI32x4U => self.extend_lanes(Pmovzxdq, true),
            O::I16x8ExtMulLowI8x16S => self.extend_and_multiply(Pmovsxbw, Pmullw, false),
            O::I16x8ExtMulHighI8x16S => self.extend_and_multiply(Pmovsxbw, Pmullw, true),
            O::I16x8ExtMulLowI8x16U => self.extend_and_multiply(Pmovzxbw, Pmullw, false),
            O::I16x8ExtMulHighI8x16U => self.extend_and_multiply(Pmovzxbw, Pmullw, true),
            O::I32x4ExtMulLowI16x8S => self.extend_and_multiply(Pmovsxwd, Pmulld, false),
            O::I32x4ExtMulHighI16x8S => self.extend_and_multiply(Pmovsxwd, Pmulld, true),
            O::I32x4ExtMulLowI16x8U => self.extend_and_multiply(Pmovzxwd, Pmulld, false),
            O::I32x4ExtMulHighI16x8U => self.extend_and_multiply(Pmovzxwd, Pmulld, true),
            O::I8x16NarrowI16x8S => self.lanes(Packsswb),
            O::I8x16NarrowI16x8U => self.lanes(Packuswb),
            O::I16x8NarrowI32x4S => self.lanes(Packssdw),
            O::I16x8NarrowI32x4U => self.lanes(Packusdw),

            O::V128And => self.lanes(Pand),
            O::V128Or => self.lanes(Por),
            O::V128Xor => self.lanes(Pxor),
            O::V128Not => self.not(),
            O::V128AndNot => {
                self.first(Self::not);
                self.lanes(Pand);
            }
            O::V128Bitselect => self.choose(),
            O::V128AnyTrue => self.any_true(),
            O::I8x16AllTrue => self.all_true(Pcmpeqb),
            O::I16x8AllTrue => self.all_true(Pcmpeqw),
            O::I32x4AllTrue => self.all_true(Pcmpeqd),
            O::I64x2AllTrue => self.all_true(Pcmpeqq),
            O::I8x16Shuffle { lanes } => self.shuffle(lanes),

            O::I8x16Splat => self.splat(Lane::B1),
            O::I16x8Splat => self.splat(Lane::B2),
            O::I32x4Splat => self.splat(Lane::B4),
            O::I64x2Splat => self.splat(Lane::B8),
            O::F32x4Splat => self.pick(0, V),
            O::F64x2Splat => self.pick(0x44, V),
            O::I8x16ExtractLaneS { lane } => self.take(Lane::B1, *lane, Some(Narrow::B1)),
            O::I8x16ExtractLaneU { lane } => self.take(Lane::B1, *lane, None),
            O::I16x8ExtractLaneS { lane } => self.take(Lane::B2, *lane, Some(Narrow::B2)),
            O::I16x8ExtractLaneU { lane } => self.take(Lane::B2, *lane, None),
            O::I32x4ExtractLane { lane } => self.take(Lane::B4, *lane, None),
            O::I64x2ExtractLane { lane } => self.take(Lane::B8, *lane, None),
            O::F32x4ExtractLane { lane } => self.pick(*lane, ValType::F32),
            O::F64x2ExtractLane { lane: 0 } => self.pick(0xE4, ValType::F64),
            O::F64x2ExtractLane { .. } => self.pick(0xEE, ValType::F64),
            O::I8x16ReplaceLane { lane } => self.put(Lane::B1, *lane),
            O::I16x8ReplaceLane { lane } => self.put(Lane::B2, *lane),
            O::I32x4ReplaceLane { lane } => self.put(Lane::B4, *lane),
            O::I64x2ReplaceLane { lane } => self.put(Lane::B8, *lane),
            O::F32x4ReplaceLane { lane } => self.put_float(Insertps, Some(lane << 4)),
            O::F64x2ReplaceLane { lane: 0 } => self.put_float(Movsd, None),
            O::F64x2ReplaceLane { .. } => self.put_float(Movlhps, None),

            O::F32x4Add => self.lanes(Addps),
            O::F64x2Add => self.lanes(Addpd),
            O::F32x4Sub => self.lanes(Subps),
            O::F64x2Sub => self.lanes(Subpd),
            O::F32x4Mul => self.lanes(Mulps),
            O::F64x2Mul => self.lanes(Mulpd),
            O::F32x4Div => self.lanes(Divps),
            O::F64x2Div => self.lanes(Divpd),
            O::F32x4Min => self.extreme(true, B4),
            O::F64x2Min => self.extreme(true, B8),
            O::F32x4Max => self.extreme(false, B4),
            O::F64x2Max => self.extreme(false, B8),
            O::F32x4Sqrt => self.each(Sqrtps),
            O::F64x2Sqrt => self.each(Sqrtpd),
            O::F32x4Neg => self.signs(B4, false),
            O::F64x2Neg => self.signs(B8, false),
            O::F32x4Abs => self.signs(B4, true),
            O::F64x2Abs => self.signs(B8, true),
            O::F32x4Nearest => self.round_lanes(Roundps, 8),
            O::F64x2Nearest => self.round_lanes(Roundpd, 8),
            O::F32x4Floor => self.round_lanes(Roundps, 9),
            O::F64x2Floor => self.round_lanes(Roundpd, 9),
            O::F32x4Ceil => self.round_lanes(Roundps, 10),
            O::F64x2Ceil => self.round_lanes(Roundpd, 10),
            O::F32x4Trunc => self.round_lanes(Roundps, 11),
            O::F64x2Trunc => self.round_lanes(Roundpd, 11),
            O::F32x4Eq => self.floats(Cmpps, EQUAL, false),
            O::F64x2Eq => self.floats(Cmppd, EQUAL, false),
            O::F32x4Ne => self.floats(Cmpps, DIFFERENT, false),
            O::F64x2Ne => self.floats(Cmppd, DIFFERENT, false),
            O::F32x4Lt => self.floats(Cmpps, LESS, false),
            O::F64x2Lt => self.floats(Cmppd, LESS, false),
            O::F32x4Le => self.floats(Cmpps, LESS_OR_EQUAL, false),
            O::F64x2Le => self.floats(Cmppd, LESS_OR_EQUAL, false),
            O::F32x4Gt => self.floats(Cmpps, LESS, true),
            O::F64x2Gt => self.floats(Cmppd, LESS, true),
            O::F32x4Ge => self.floats(Cmpps, LESS_OR_EQUAL, true),
            O::F64x2Ge => self.floats(Cmppd, LESS_OR_EQUAL, true),
            other => return Err(format!("the instruction {other:?}")),
        }
        Ok(())
    }

    /// The lanes where `op` does not hold.
    fn unlike(&mut self, op: Packed) {
        self.first(|g| g.lanes(op));
        self.not();
    }
}
