//! The operations on vectors of 16 bytes. Most are one instruction here.

use super::asm::Asm;
use super::neon::Neon::{self, *};
use super::{FLOAT_ROOM, FLOAT_ROOMS, ROOM};
use crate::func::{At, Gen, Test, Value};
use crate::target::{Cond, Lane, Reg, Size, Target, Xmm};
use wasmparser::{Operator, ValType};

const V: ValType = ValType::V128;

impl Gen<'_, '_, Asm> {
    /// `write(to, a, b)`.
    fn two(&mut self, write: impl FnOnce(&mut Asm, Xmm, Xmm, Xmm)) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        let to = self.float_result(Some(a));
        write(&mut self.a, to, a, b);
        self.done_float(a, to);
        self.done_float(b, to);
        self.push_float(to, V);
    }

    fn lanes(&mut self, op: Neon) {
        self.two(|x, to, a, b| x.neon(op, to, a, b));
    }

    /// `op` with its operands the other way round: `x < y` is `y > x`.
    fn turned(&mut self, op: Neon) {
        self.two(|x, to, a, b| x.neon(op, to, b, a));
    }

    /// The lanes where `op` does not hold.
    fn unlike(&mut self, op: Neon) {
        self.two(|x, to, a, b| {
            x.neon(op, to, a, b);
            x.neon_one(Not, to, to);
        });
    }

    fn each(&mut self, op: Neon) {
        self.float_unary(V, |x, to, a| x.neon_one(op, to, a));
    }

    /// The lanes of both, each half as wide.
    fn narrow(&mut self, low: Neon, high: Neon) {
        self.two(|x, to, a, b| {
            x.neon_one(low, FLOAT_ROOM, a);
            x.neon_one(high, FLOAT_ROOM, b);
            x.fmov(to, FLOAT_ROOM);
        });
    }

    /// No instruction multiplies lanes of 64 bits.
    fn multiply_wide(&mut self) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        let t = self.alloc();
        for k in 0..2 {
            self.a.lane_to_int(Lane::B8, false, t, a, k);
            self.a.lane_to_int(Lane::B8, false, ROOM, b, k);
            self.a.multiply(Size::B8, t, t, ROOM);
            self.a.int_to_lane(Lane::B8, FLOAT_ROOM, t, k);
        }
        self.free(t);
        self.free_float(b);
        let to = self.float_result(Some(a));
        self.a.fmov(to, FLOAT_ROOM);
        self.done_float(a, to);
        self.push_float(to, V);
    }

    /// `write` leaves a vector whose first word, against 0, gives the `answer`.
    fn ask(&mut self, answer: Cond, write: impl FnOnce(&mut Asm, Xmm)) {
        let v = self.pop();
        let x = self.xmm(v);
        write(&mut self.a, x);
        self.free_float(x);
        self.a.bits_to_int(Size::B8, ROOM, FLOAT_ROOM);
        self.a.compare_imm(Size::B8, ROOM, 0);
        self.push_flags(Test::Is(answer));
    }

    /// The bits of the first where the mask is set, of the second elsewhere.
    fn choose(&mut self) {
        let (m, y, x) = (self.pop(), self.pop(), self.pop());
        let (mask, b, a) = (self.xmm(m), self.xmm(y), self.xmm(x));
        self.a.fmov(FLOAT_ROOM, mask);
        self.a.neon(Bsl, FLOAT_ROOM, a, b);
        for x in [mask, a, b] {
            self.free_float(x);
        }
        let to = self.float_result(None);
        self.a.fmov(to, FLOAT_ROOM);
        self.push_float(to, V);
    }

    fn shuffle(&mut self, lanes: &[u8; 16]) {
        let (y, x) = (self.pop(), self.pop());
        let (a, b) = (self.xmm(x), self.xmm(y));
        // The table is two registers in a row.
        let [first, second] = FLOAT_ROOMS;
        self.a.fmov(first, a);
        self.a.fmov(second, b);
        let which = Value {
            at: At::Wide(u128::from_le_bytes(*lanes)),
            ty: V,
        };
        self.read_float(which, FLOAT_ROOM);
        self.free_float(b);
        let to = self.float_result(Some(a));
        self.a.neon(Tbl2, to, first, FLOAT_ROOM);
        self.done_float(a, to);
        self.push_float(to, V);
    }

    fn splat(&mut self, lane: Lane) {
        let v = self.pop();
        let r = self.int(v);
        let to = self.float_result(None);
        self.a.splat(lane, to, r);
        self.free(r);
        self.push_float(to, V);
    }

    /// Lane `k` of a vector, or a float in every lane of one.
    fn pick(&mut self, lane: Lane, k: u8, ty: ValType) {
        self.float_unary(ty, |x, to, a| x.splat_lane(lane, to, a, k));
    }

    fn take(&mut self, lane: Lane, k: u8, signed: bool) {
        let v = self.pop();
        let x = self.xmm(v);
        let to = self.result(None);
        self.a.lane_to_int(lane, signed, to, x, k);
        self.free_float(x);
        let wide = lane == Lane::B8;
        self.push(to, if wide { ValType::I64 } else { ValType::I32 });
    }

    fn put(&mut self, lane: Lane, k: u8) {
        let v = self.pop();
        let r: Reg = self.int(v);
        self.float_unary(V, |x, to, a| {
            if to != a {
                x.fmov(to, a);
            }
            x.int_to_lane(lane, to, r, k);
        });
        self.free(r);
    }

    fn put_float(&mut self, lane: Lane, k: u8) {
        self.two(|x, to, a, b| {
            x.fmov(FLOAT_ROOM, a);
            x.lane_to_lane(lane, FLOAT_ROOM, k, b, 0);
            x.fmov(to, FLOAT_ROOM);
        });
    }

    pub fn vector_op(&mut self, op: &Operator) -> Result<(), String> {
        use Operator as O;
        match op {
            O::I8x16Add => self.lanes(Add1),
            O::I16x8Add => self.lanes(Add2),
            O::I32x4Add => self.lanes(Add4),
            O::I64x2Add => self.lanes(Add8),
            O::I8x16Sub => self.lanes(Sub1),
            O::I16x8Sub => self.lanes(Sub2),
            O::I32x4Sub => self.lanes(Sub4),
            O::I64x2Sub => self.lanes(Sub8),
            O::I16x8Mul => self.lanes(Mul2),
            O::I32x4Mul => self.lanes(Mul4),
            O::I64x2Mul => self.multiply_wide(),
            O::I8x16Neg => self.each(Neg1),
            O::I16x8Neg => self.each(Neg2),
            O::I32x4Neg => self.each(Neg4),
            O::I64x2Neg => self.each(Neg8),
            O::I8x16MinS => self.lanes(Smin1),
            O::I16x8MinS => self.lanes(Smin2),
            O::I32x4MinS => self.lanes(Smin4),
            O::I8x16MinU => self.lanes(Umin1),
            O::I16x8MinU => self.lanes(Umin2),
            O::I32x4MinU => self.lanes(Umin4),
            O::I8x16MaxS => self.lanes(Smax1),
            O::I16x8MaxS => self.lanes(Smax2),
            O::I32x4MaxS => self.lanes(Smax4),
            O::I8x16MaxU => self.lanes(Umax1),
            O::I16x8MaxU => self.lanes(Umax2),
            O::I32x4MaxU => self.lanes(Umax4),

            O::I8x16Eq => self.lanes(Cmeq1),
            O::I16x8Eq => self.lanes(Cmeq2),
            O::I32x4Eq => self.lanes(Cmeq4),
            O::I64x2Eq => self.lanes(Cmeq8),
            O::I8x16Ne => self.unlike(Cmeq1),
            O::I16x8Ne => self.unlike(Cmeq2),
            O::I32x4Ne => self.unlike(Cmeq4),
            O::I64x2Ne => self.unlike(Cmeq8),
            O::I8x16GtS => self.lanes(Cmgt1),
            O::I16x8GtS => self.lanes(Cmgt2),
            O::I32x4GtS => self.lanes(Cmgt4),
            O::I64x2GtS => self.lanes(Cmgt8),
            O::I8x16GeS => self.lanes(Cmge1),
            O::I16x8GeS => self.lanes(Cmge2),
            O::I32x4GeS => self.lanes(Cmge4),
            O::I64x2GeS => self.lanes(Cmge8),
            O::I8x16LtS => self.turned(Cmgt1),
            O::I16x8LtS => self.turned(Cmgt2),
            O::I32x4LtS => self.turned(Cmgt4),
            O::I64x2LtS => self.turned(Cmgt8),
            O::I8x16LeS => self.turned(Cmge1),
            O::I16x8LeS => self.turned(Cmge2),
            O::I32x4LeS => self.turned(Cmge4),
            O::I64x2LeS => self.turned(Cmge8),
            O::I8x16GtU => self.lanes(Cmhi1),
            O::I16x8GtU => self.lanes(Cmhi2),
            O::I32x4GtU => self.lanes(Cmhi4),
            O::I8x16GeU => self.lanes(Cmhs1),
            O::I16x8GeU => self.lanes(Cmhs2),
            O::I32x4GeU => self.lanes(Cmhs4),
            O::I8x16LtU => self.turned(Cmhi1),
            O::I16x8LtU => self.turned(Cmhi2),
            O::I32x4LtU => self.turned(Cmhi4),
            O::I8x16LeU => self.turned(Cmhs1),
            O::I16x8LeU => self.turned(Cmhs2),
            O::I32x4LeU => self.turned(Cmhs4),

            O::I16x8ExtendLowI8x16S => self.each(Sxtl1),
            O::I16x8ExtendHighI8x16S => self.each(SxtlHigh1),
            O::I16x8ExtendLowI8x16U => self.each(Uxtl1),
            O::I16x8ExtendHighI8x16U => self.each(UxtlHigh1),
            O::I32x4ExtendLowI16x8S => self.each(Sxtl2),
            O::I32x4ExtendHighI16x8S => self.each(SxtlHigh2),
            O::I32x4ExtendLowI16x8U => self.each(Uxtl2),
            O::I32x4ExtendHighI16x8U => self.each(UxtlHigh2),
            O::I64x2ExtendLowI32x4S => self.each(Sxtl4),
            O::I64x2ExtendHighI32x4S => self.each(SxtlHigh4),
            O::I64x2ExtendLowI32x4U => self.each(Uxtl4),
            O::I64x2ExtendHighI32x4U => self.each(UxtlHigh4),
            O::I16x8ExtMulLowI8x16S => self.lanes(Smull1),
            O::I16x8ExtMulHighI8x16S => self.lanes(SmullHigh1),
            O::I16x8ExtMulLowI8x16U => self.lanes(Umull1),
            O::I16x8ExtMulHighI8x16U => self.lanes(UmullHigh1),
            O::I32x4ExtMulLowI16x8S => self.lanes(Smull2),
            O::I32x4ExtMulHighI16x8S => self.lanes(SmullHigh2),
            O::I32x4ExtMulLowI16x8U => self.lanes(Umull2),
            O::I32x4ExtMulHighI16x8U => self.lanes(UmullHigh2),
            O::I8x16NarrowI16x8S => self.narrow(Sqxtn1, SqxtnHigh1),
            O::I8x16NarrowI16x8U => self.narrow(Sqxtun1, SqxtunHigh1),
            O::I16x8NarrowI32x4S => self.narrow(Sqxtn2, SqxtnHigh2),
            O::I16x8NarrowI32x4U => self.narrow(Sqxtun2, SqxtunHigh2),

            O::V128And => self.lanes(And),
            O::V128Or => self.lanes(Orr),
            O::V128Xor => self.lanes(Eor),
            O::V128Not => self.each(Not),
            O::V128AndNot => self.lanes(Bic),
            O::V128Bitselect => self.choose(),
            O::V128AnyTrue => self.ask(Cond::Ne, |a, x| a.neon_one(Umaxv, FLOAT_ROOM, x)),
            O::I8x16AllTrue => self.ask(Cond::Ne, |a, x| a.neon_one(Uminv1, FLOAT_ROOM, x)),
            O::I16x8AllTrue => self.ask(Cond::Ne, |a, x| a.neon_one(Uminv2, FLOAT_ROOM, x)),
            O::I32x4AllTrue => self.ask(Cond::Ne, |a, x| a.neon_one(Uminv4, FLOAT_ROOM, x)),
            O::I64x2AllTrue => {
                // A lane that is 0 becomes ones.
                self.ask(Cond::E, |a, x| {
                    a.neon_one(CmeqZero8, FLOAT_ROOM, x);
                    a.neon_one(Umaxv, FLOAT_ROOM, FLOAT_ROOM);
                });
            }
            O::I8x16Shuffle { lanes } => self.shuffle(lanes),

            O::I8x16Splat => self.splat(Lane::B1),
            O::I16x8Splat => self.splat(Lane::B2),
            O::I32x4Splat => self.splat(Lane::B4),
            O::I64x2Splat => self.splat(Lane::B8),
            O::F32x4Splat => self.pick(Lane::B4, 0, V),
            O::F64x2Splat => self.pick(Lane::B8, 0, V),
            O::I8x16ExtractLaneS { lane } => self.take(Lane::B1, *lane, true),
            O::I8x16ExtractLaneU { lane } => self.take(Lane::B1, *lane, false),
            O::I16x8ExtractLaneS { lane } => self.take(Lane::B2, *lane, true),
            O::I16x8ExtractLaneU { lane } => self.take(Lane::B2, *lane, false),
            O::I32x4ExtractLane { lane } => self.take(Lane::B4, *lane, false),
            O::I64x2ExtractLane { lane } => self.take(Lane::B8, *lane, false),
            O::F32x4ExtractLane { lane } => self.pick(Lane::B4, *lane, ValType::F32),
            O::F64x2ExtractLane { lane } => self.pick(Lane::B8, *lane, ValType::F64),
            O::I8x16ReplaceLane { lane } => self.put(Lane::B1, *lane),
            O::I16x8ReplaceLane { lane } => self.put(Lane::B2, *lane),
            O::I32x4ReplaceLane { lane } => self.put(Lane::B4, *lane),
            O::I64x2ReplaceLane { lane } => self.put(Lane::B8, *lane),
            O::F32x4ReplaceLane { lane } => self.put_float(Lane::B4, *lane),
            O::F64x2ReplaceLane { lane } => self.put_float(Lane::B8, *lane),

            O::F32x4Add => self.lanes(Fadd4),
            O::F64x2Add => self.lanes(Fadd8),
            O::F32x4Sub => self.lanes(Fsub4),
            O::F64x2Sub => self.lanes(Fsub8),
            O::F32x4Mul => self.lanes(Fmul4),
            O::F64x2Mul => self.lanes(Fmul8),
            O::F32x4Div => self.lanes(Fdiv4),
            O::F64x2Div => self.lanes(Fdiv8),
            O::F32x4Min => self.lanes(Fmin4),
            O::F64x2Min => self.lanes(Fmin8),
            O::F32x4Max => self.lanes(Fmax4),
            O::F64x2Max => self.lanes(Fmax8),
            O::F32x4Sqrt => self.each(Fsqrt4),
            O::F64x2Sqrt => self.each(Fsqrt8),
            O::F32x4Neg => self.each(Fneg4),
            O::F64x2Neg => self.each(Fneg8),
            O::F32x4Abs => self.each(Fabs4),
            O::F64x2Abs => self.each(Fabs8),
            O::F32x4Nearest => self.each(Frintn4),
            O::F64x2Nearest => self.each(Frintn8),
            O::F32x4Floor => self.each(Frintm4),
            O::F64x2Floor => self.each(Frintm8),
            O::F32x4Ceil => self.each(Frintp4),
            O::F64x2Ceil => self.each(Frintp8),
            O::F32x4Trunc => self.each(Frintz4),
            O::F64x2Trunc => self.each(Frintz8),
            O::F32x4Eq => self.lanes(Fcmeq4),
            O::F64x2Eq => self.lanes(Fcmeq8),
            O::F32x4Ne => self.unlike(Fcmeq4),
            O::F64x2Ne => self.unlike(Fcmeq8),
            O::F32x4Gt => self.lanes(Fcmgt4),
            O::F64x2Gt => self.lanes(Fcmgt8),
            O::F32x4Ge => self.lanes(Fcmge4),
            O::F64x2Ge => self.lanes(Fcmge8),
            O::F32x4Lt => self.turned(Fcmgt4),
            O::F64x2Lt => self.turned(Fcmgt8),
            O::F32x4Le => self.turned(Fcmge4),
            O::F64x2Le => self.turned(Fcmge8),
            other => return Err(format!("the instruction {other:?}")),
        }
        Ok(())
    }
}
