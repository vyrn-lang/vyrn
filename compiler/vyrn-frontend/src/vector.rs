//! `Simd<T, N>`: which vectors exist and which lanes each operation takes. The
//! checker refuses the rest, so a backend has an instruction, or a short run of
//! them, for every vector it meets.

use crate::ast::{Arg, Expr, Head, Intrinsic, Norm, Type};
use crate::rules::{rule, Rule};
use crate::types::{self, Decls};

/// The bytes one instruction computes with. A vector is one, two or four parts of
/// this size.
pub const BYTES: u32 = 16;

/// The parts of the largest vector.
pub const PARTS: u32 = 4;

/// The prefix of the internal name of a function of `Simd`: `Simd.splat(x)` is
/// the call `@simd_splat`.
pub const CALL: &str = "@simd_";

/// Whether `Simd<lane, n>` is a vector: a number's lanes fill its parts, and a
/// mask has as many lanes as a vector it compares.
pub fn exists(lane: &Type, n: usize) -> bool {
    n >= 2 && n <= (BYTES * PARTS) as usize && n.is_power_of_two() && parts(lane, n as u32) > 0
}

/// The parts of `Simd<lane, n>`, or 0 where its lanes fill none. A mask of at most
/// 16 lanes is one part, whatever it compared, and a longer one has 16 in each.
pub fn parts(lane: &Type, n: u32) -> u32 {
    match (lane, width(lane)) {
        (Type::Bool, _) => n.div_ceil(BYTES),
        (_, Some(w)) if (w * n).is_multiple_of(BYTES) && w * n <= BYTES * PARTS => w * n / BYTES,
        _ => 0,
    }
}

/// The bytes of a number lane.
pub fn width(lane: &Type) -> Option<u32> {
    match lane {
        Type::IntN { bits, .. } => Some(u32::from(*bits) / 8),
        Type::Float32 => Some(4),
        Type::Int | Type::Float => Some(8),
        _ => None,
    }
}

/// The operation of an internal name: `@simd_splat` is `splat`.
pub fn op(name: &str) -> Option<&str> {
    name.strip_prefix(CALL)
}

/// The operands of the lane-wise operation `op` on lanes of `lane`, or `None`
/// where it has no such operation.
pub fn lane_wise(op: &str, lane: &Type) -> Option<usize> {
    let float = matches!(lane, Type::Float | Type::Float32);
    match op {
        "min" | "max" if width(lane).is_some() || matches!(lane, Type::Param(_)) => Some(2),
        "sqrt" | "ceil" | "floor" | "trunc" | "nearest" if float => Some(1),
        _ => None,
    }
}

/// Why the operation `op` on 16 bytes of lanes `lane` takes several instructions, or
/// `None` where one does it or `op` is no vector's. `known` says that a lane index is
/// a constant.
pub fn several(op: &str, lane: &Type, known: bool) -> Option<&'static str> {
    let wide = matches!(lane, Type::Int | Type::IntN { bits: 64, .. });
    match op {
        "*" if width(lane) == Some(1) => Some("wasm multiplies no 8-bit lanes"),
        "<" | "<=" | ">" | ">="
            if wide && !matches!(lane, Type::Int | Type::IntN { signed: true, .. }) =>
        {
            Some("wasm compares 64-bit lanes as signed only")
        }
        "min" | "max" if wide => Some("wasm has no `min` or `max` of 64-bit integers"),
        "lane" | "replaceLane" if !known => {
            Some("the program computes the index, so the lane is reached through memory")
        }
        "total" => Some("it adds the lanes one after another"),
        _ => None,
    }
}

/// The lane type and count of a vector, the count a literal or a const
/// parameter.
pub fn of(ty: &Type) -> Option<(&Type, &Norm)> {
    match ty.as_intrinsic()? {
        (Intrinsic::Simd, lane, n) => Some((lane, n)),
        _ => None,
    }
}

/// The vector of `n` lanes of `lane`.
pub fn with(lane: Type, n: Norm) -> Type {
    let args = [Arg::Type(lane), Arg::Const(n)];
    Type::App(Head::Intrinsic(Intrinsic::Simd), args.into())
}

/// The mask a comparison of two vectors of `n` lanes gives.
pub fn mask(n: &Norm) -> Type {
    with(Type::Bool, n.clone())
}

/// Why `ty` is no vector, where it is written as one. A parameter decides later.
pub fn fault(ty: &Type, types: &dyn Decls) -> Option<Rule> {
    let (written, n) = of(ty)?;
    let lane = types::resolve(written, types);
    if matches!(lane, Type::Param(_) | Type::Err) {
        return None;
    }
    let number = lane == Type::Bool || width(&lane).is_some();
    if !number || n.size().is_some_and(|n| !exists(&lane, n)) {
        return Some(rule!(VectorShape, ty));
    }
    // An alias is the type it names; any other declaration has a `where`.
    let ruled = types::decl_name(written).is_some() && types::chained(written, types).is_none();
    ruled.then(|| rule!(LaneRule, ty, lane = written))
}

/// Whether `e` is `Simd.splat(..)` or `Simd.load(..)` with no vector written:
/// it has the type of the operand beside it.
pub fn unsized_call(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, type_args, .. }
        if type_args.is_empty() && matches!(op(name), Some("splat" | "load")))
}

/// The internal name of the function `name` of a vector called on `args`.
pub fn call(args: &mut Vec<Expr>, name: &str) -> String {
    // `Simd.of([a, b])` builds no array: each element is a lane.
    if let ("of", [Expr::ArrayLit { elems, .. }]) = (name, args.as_mut_slice()) {
        *args = std::mem::take(elems);
    }
    [CALL, name].concat()
}
