//! `Simd<T, N>`: which vectors exist and which lanes each operation takes. The
//! checker refuses the rest, so a backend has an instruction, or a short run of
//! them, for every vector it meets.

use crate::ast::{Arg, Expr, Head, Intrinsic, Norm, Type};
use crate::rules::{rule, Rule};
use crate::types::{self, Decls};

/// The bytes of every vector.
pub const BYTES: u32 = 16;

/// The prefix of the internal name of a function of `Simd`: `Simd.splat(x)` is
/// the call `@simdSplat`.
pub const CALL: &str = "@simd";

/// Whether `Simd<lane, n>` is a vector: its lanes fill [`BYTES`], and a mask's
/// are as wide as those of the vector it compares.
pub fn exists(lane: &Type, n: usize) -> bool {
    match lane {
        Type::Bool => [2, 4, 8, 16].contains(&n),
        _ => width(lane).is_some_and(|w| w as usize * n == BYTES as usize),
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

/// The operation of an internal name: `@simdSplat` is `splat`.
pub fn op(name: &str) -> Option<String> {
    let op = name.strip_prefix(CALL)?;
    let mut rest = op.chars();
    let mut said = String::with_capacity(op.len());
    said.extend(rest.next()?.to_lowercase());
    said.push_str(rest.as_str());
    Some(said)
}

/// The operands of the lane-wise operation `op` on lanes of `lane`, or `None`
/// where it has no such operation.
pub fn lane_wise(op: &str, lane: &Type) -> Option<usize> {
    let float = matches!(lane, Type::Float | Type::Float32);
    match op {
        "min" | "max" if width(lane).is_some() => Some(2),
        "sqrt" | "ceil" | "floor" | "trunc" | "nearest" if float => Some(1),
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
        if type_args.is_empty() && matches!(op(name).as_deref(), Some("splat" | "load")))
}

/// The internal name of the function `name` of a vector called on `args`.
pub fn call(args: &mut Vec<Expr>, name: &str) -> String {
    // `Simd.of([a, b])` builds no array: each element is a lane.
    if let ("of", [Expr::ArrayLit { elems, .. }]) = (name, args.as_mut_slice()) {
        *args = std::mem::take(elems);
    }
    let mut called = String::with_capacity(CALL.len() + name.len());
    called.push_str(CALL);
    let mut rest = name.chars();
    called.extend(rest.next().into_iter().flat_map(char::to_uppercase));
    called.push_str(rest.as_str());
    called
}
