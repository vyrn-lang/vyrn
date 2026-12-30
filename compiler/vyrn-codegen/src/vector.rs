//! The instructions of `Simd<T, N>`: one table by lane, read by every operation
//! of [`crate::direct`]. Where wasm has no instruction for a lane, the few that
//! give its result stand here too.

use vyrn_frontend::ast::{BinOp, Type};
use vyrn_frontend::vector;
use wasm_encoder::{Instruction, Instruction::*, ValType};

use crate::wasm::Frame;

/// A lane as wasm splits a `v128`. A mask's lane is all ones or all zeros and as
/// wide as those of the vector it compares.
#[derive(Clone, Copy, PartialEq)]
pub enum Lane {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}
use Lane::*;

/// A vector's lane, whether it is signed, how many it has, and the `v128` values
/// that hold them, `per` lanes in each.
#[derive(Clone)]
pub struct Vector {
    pub ty: Type,
    pub lane: Type,
    pub n: u32,
    pub parts: u32,
    pub per: u32,
    at: Lane,
    signed: bool,
}

/// The entry of the six written in the order of [`Lane`].
macro_rules! by_lane {
    ($at:expr, $($i:expr),+) => { [$($i),+][$at as usize].clone() };
}

impl Vector {
    /// The vector `ty` is, resolved.
    pub fn of(ty: &Type) -> Option<Vector> {
        let (n, lane) = ty.lanes()?;
        let n = u32::from(n);
        let at = match lane {
            Type::Float32 => F32,
            Type::Float => F64,
            _ => match vector::width(&lane).unwrap_or(vector::BYTES / n.min(vector::BYTES)) {
                1 => I8,
                2 => I16,
                4 => I32,
                _ => I64,
            },
        };
        let parts = vector::parts(&lane, n);
        Some(Vector {
            ty: ty.clone(),
            lane: lane.clone(),
            n,
            parts,
            per: n / parts.max(1),
            at,
            signed: !matches!(lane, Type::IntN { signed: false, .. }),
        })
    }

    fn mask(&self) -> bool {
        self.lane == Type::Bool
    }

    fn float(&self) -> bool {
        matches!(self.at, F32 | F64)
    }

    /// The bytes of a lane.
    pub fn width(&self) -> u32 {
        vector::BYTES / self.per
    }

    pub fn splat(&self) -> Instruction<'static> {
        by_lane!(self.at, I8x16Splat, I16x8Splat, I32x4Splat, I64x2Splat, F32x4Splat, F64x2Splat)
    }

    /// Lane `k` as a value of the lane's type.
    pub fn extract(&self, b: &mut Frame, k: u8) {
        b.ins(&match (self.at, self.signed) {
            (I8, true) => I8x16ExtractLaneS(k),
            (I8, false) => I8x16ExtractLaneU(k),
            (I16, true) => I16x8ExtractLaneS(k),
            (I16, false) => I16x8ExtractLaneU(k),
            (I32, _) => I32x4ExtractLane(k),
            (I64, _) => I64x2ExtractLane(k),
            (F32, _) => F32x4ExtractLane(k),
            (F64, _) => F64x2ExtractLane(k),
        });
        // A `Bool` is 0 or 1, and two `eqz` make it so.
        if self.mask() {
            b.ins(if self.at == I64 { &I64Eqz } else { &I32Eqz });
            b.ins(&I32Eqz);
        }
    }

    pub fn replace(&self, k: u8) -> Instruction<'static> {
        by_lane!(
            self.at,
            I8x16ReplaceLane(k),
            I16x8ReplaceLane(k),
            I32x4ReplaceLane(k),
            I64x2ReplaceLane(k),
            F32x4ReplaceLane(k),
            F64x2ReplaceLane(k)
        )
    }

    /// Whether every lane of a mask is set. `v128.any_true` needs no lane width.
    pub fn all_true(&self) -> Instruction<'static> {
        match self.at {
            I8 => I8x16AllTrue,
            I16 => I16x8AllTrue,
            I32 | F32 => I32x4AllTrue,
            I64 | F64 => I64x2AllTrue,
        }
    }

    /// A sign-bit flip on floats, so a zero keeps its sign. Integers wrap.
    pub fn neg(&self) -> Instruction<'static> {
        by_lane!(self.at, I8x16Neg, I16x8Neg, I32x4Neg, I64x2Neg, F32x4Neg, F64x2Neg)
    }

    /// The lane-wise operation `op` over the operands on the stack, or false
    /// where the vector has none ([`vector::lane_wise`]). `min` and `max`
    /// propagate a NaN in either operand and order `-0.0` below `+0.0`, and
    /// `nearest` rounds ties to even, as wasm does.
    pub fn lane_wise(&self, b: &mut Frame, op: &str) -> bool {
        let wide = self.at == F64;
        let two = |s: Instruction<'static>, d: Instruction<'static>| if wide { d } else { s };
        let ins = match op {
            "sqrt" if self.float() => two(F32x4Sqrt, F64x2Sqrt),
            "ceil" if self.float() => two(F32x4Ceil, F64x2Ceil),
            "floor" if self.float() => two(F32x4Floor, F64x2Floor),
            "trunc" if self.float() => two(F32x4Trunc, F64x2Trunc),
            "nearest" if self.float() => two(F32x4Nearest, F64x2Nearest),
            "min" | "max" if !self.mask() => match (self.at, op == "min", self.signed) {
                (I8, true, true) => I8x16MinS,
                (I8, true, false) => I8x16MinU,
                (I8, false, true) => I8x16MaxS,
                (I8, false, false) => I8x16MaxU,
                (I16, true, true) => I16x8MinS,
                (I16, true, false) => I16x8MinU,
                (I16, false, true) => I16x8MaxS,
                (I16, false, false) => I16x8MaxU,
                (I32, true, true) => I32x4MinS,
                (I32, true, false) => I32x4MinU,
                (I32, false, true) => I32x4MaxS,
                (I32, false, false) => I32x4MaxU,
                (F32 | F64, true, _) => two(F32x4Min, F64x2Min),
                (F32 | F64, false, _) => two(F32x4Max, F64x2Max),
                // No 64-bit `min`: the lanes the comparison picks.
                (I64, min, _) => {
                    let (l, r) = self.pair(b);
                    b.ins(&LocalGet(l)).ins(&LocalGet(r));
                    b.ins(&LocalGet(l)).ins(&LocalGet(r));
                    self.binary(b, if min { BinOp::Lt } else { BinOp::Gt });
                    V128Bitselect
                }
            },
            _ => return false,
        };
        b.ins(&ins);
        true
    }

    /// Takes the two operands on the stack to locals.
    fn pair(&self, b: &mut Frame) -> (u32, u32) {
        let (l, r) = (b.local(ValType::V128), b.local(ValType::V128));
        b.ins(&LocalSet(r)).ins(&LocalSet(l));
        (l, r)
    }

    /// The operator `op` over the operands on the stack, or false where the
    /// vector has none. Integers wrap. A float comparison is ordered, so false on
    /// a NaN, and `!=` is unordered: the pairing scalar floats use. A
    /// comparison's result is a mask.
    pub fn binary(&self, b: &mut Frame, op: BinOp) -> bool {
        use BinOp::*;
        let (at, s) = (self.at, self.signed);
        let pick =
            |signed: Instruction<'static>, not: Instruction<'static>| if s { signed } else { not };
        let ins = match op {
            BitAnd if !self.float() => V128And,
            BitOr if !self.float() => V128Or,
            BitXor if !self.float() => V128Xor,
            _ if self.mask() => return false,
            Add => by_lane!(at, I8x16Add, I16x8Add, I32x4Add, I64x2Add, F32x4Add, F64x2Add),
            Sub => by_lane!(at, I8x16Sub, I16x8Sub, I32x4Sub, I64x2Sub, F32x4Sub, F64x2Sub),
            // No 8-bit `mul`: the low byte of each 16-bit product.
            Mul if at == I8 => {
                let (l, r) = self.pair(b);
                b.ins(&LocalGet(l)).ins(&LocalGet(r));
                b.ins(&I16x8ExtMulLowI8x16U);
                b.ins(&LocalGet(l)).ins(&LocalGet(r));
                b.ins(&I16x8ExtMulHighI8x16U);
                I8x16Shuffle(std::array::from_fn(|k| 2 * k as u8))
            }
            Mul => by_lane!(at, Nop, I16x8Mul, I32x4Mul, I64x2Mul, F32x4Mul, F64x2Mul),
            Div if self.float() => {
                if at == F64 {
                    F64x2Div
                } else {
                    F32x4Div
                }
            }
            Eq => by_lane!(at, I8x16Eq, I16x8Eq, I32x4Eq, I64x2Eq, F32x4Eq, F64x2Eq),
            NotEq => by_lane!(at, I8x16Ne, I16x8Ne, I32x4Ne, I64x2Ne, F32x4Ne, F64x2Ne),
            Lt | LtEq | Gt | GtEq => {
                // No unsigned 64-bit comparison: with the top bit of each lane
                // flipped, the signed one gives the unsigned order.
                if at == I64 && !s {
                    let top = V128Const((1i128 << 127) | (1i128 << 63));
                    let (l, r) = self.pair(b);
                    b.ins(&LocalGet(l)).ins(&top).ins(&V128Xor);
                    b.ins(&LocalGet(r)).ins(&top).ins(&V128Xor);
                }
                match op {
                    Lt => by_lane!(
                        at,
                        pick(I8x16LtS, I8x16LtU),
                        pick(I16x8LtS, I16x8LtU),
                        pick(I32x4LtS, I32x4LtU),
                        I64x2LtS,
                        F32x4Lt,
                        F64x2Lt
                    ),
                    LtEq => by_lane!(
                        at,
                        pick(I8x16LeS, I8x16LeU),
                        pick(I16x8LeS, I16x8LeU),
                        pick(I32x4LeS, I32x4LeU),
                        I64x2LeS,
                        F32x4Le,
                        F64x2Le
                    ),
                    Gt => by_lane!(
                        at,
                        pick(I8x16GtS, I8x16GtU),
                        pick(I16x8GtS, I16x8GtU),
                        pick(I32x4GtS, I32x4GtU),
                        I64x2GtS,
                        F32x4Gt,
                        F64x2Gt
                    ),
                    _ => by_lane!(
                        at,
                        pick(I8x16GeS, I8x16GeU),
                        pick(I16x8GeS, I16x8GeU),
                        pick(I32x4GeS, I32x4GeU),
                        I64x2GeS,
                        F32x4Ge,
                        F64x2Ge
                    ),
                }
            }
            _ => return false,
        };
        b.ins(&ins);
        true
    }

    /// The parts of the mask that comparing this vector's parts `from` gave, on the
    /// stack: two masks join into one of lanes half as wide until the mask has as
    /// many parts as its type.
    pub fn narrow(&self, b: &mut Frame, mut from: Vec<u32>) {
        let mut at = self.at;
        while from.len() as u32 > vector::parts(&Type::Bool, self.n) {
            from = (from.chunks(2))
                .map(|two| {
                    b.ins(&LocalGet(two[0])).ins(&LocalGet(two[1]));
                    // A lane of ones is -1, which a signed narrowing keeps.
                    b.ins(&match at {
                        I8 | I16 => I8x16NarrowI16x8S,
                        I32 | F32 => I16x8NarrowI32x4S,
                        I64 | F64 => {
                            I8x16Shuffle([0, 1, 2, 3, 8, 9, 10, 11, 16, 17, 18, 19, 24, 25, 26, 27])
                        }
                    });
                    let l = b.local(ValType::V128);
                    b.ins(&LocalSet(l));
                    l
                })
                .collect();
            at = match at {
                I64 | F64 => I32,
                I32 | F32 => I16,
                _ => I8,
            };
        }
        for l in from {
            b.ins(&LocalGet(l));
        }
    }

    /// The parts of a mask as wide as this vector's lanes, from the parts `from` of a
    /// mask of its lane count: [`Self::narrow`] undone.
    pub fn widen(&self, b: &mut Frame, mut from: Vec<u32>) -> Vec<u32> {
        while (from.len() as u32) < self.parts {
            let lane = vector::BYTES * from.len() as u32 / self.n;
            from = (from.iter())
                .flat_map(|l| [(l, false), (l, true)])
                .map(|(l, high)| {
                    b.ins(&LocalGet(*l));
                    b.ins(match (lane, high) {
                        (1, false) => &I16x8ExtendLowI8x16S,
                        (1, true) => &I16x8ExtendHighI8x16S,
                        (2, false) => &I32x4ExtendLowI16x8S,
                        (2, true) => &I32x4ExtendHighI16x8S,
                        (_, false) => &I64x2ExtendLowI32x4S,
                        (_, true) => &I64x2ExtendHighI32x4S,
                    });
                    let l = b.local(ValType::V128);
                    b.ins(&LocalSet(l));
                    l
                })
                .collect();
        }
        from
    }
}
