// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Operator, Protocol, Ty};
use crate::ast::{BinOp, Capability, Sign, Type, UnOp};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13990;

pub const COUNT: usize = 48;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", requires: &[], assoc: &[], ctor: false, line: 292, members: &[
        Member { name: "release", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 293 },
    ] },
    Protocol { name: "MustUse", requires: &[], assoc: &[], ctor: false, line: 296, members: &[
    ] },
    Protocol { name: "Scoped", requires: &[], assoc: &[], ctor: false, line: 298, members: &[
    ] },
    Protocol { name: "Show", requires: &[], assoc: &[], ctor: false, line: 300, members: &[
        Member { name: "toString", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Named("String"), result_cap: None, line: 301 },
    ] },
    Protocol { name: "Hashable", requires: &[], assoc: &[], ctor: false, line: 304, members: &[
        Member { name: "hash", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 305 },
    ] },
    Protocol { name: "Fallible", requires: &[], assoc: &[("Output", None), ("Failure", None)], ctor: false, line: 314, members: &[
        Member { name: "isSuccess", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 317 },
        Member { name: "success", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 318 },
        Member { name: "failure", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 319 },
        Member { name: "fail", recv: None, binder: &[], params: &[(Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 320 },
    ] },
    Protocol { name: "Copy", requires: &[], assoc: &[], ctor: false, line: 323, members: &[
        Member { name: "copy", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Implementer, result_cap: None, line: 324 },
    ] },
    Protocol { name: "Index", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, line: 327, members: &[
        Member { name: "at", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 330 },
    ] },
    Protocol { name: "IndexStore", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, line: 333, members: &[
        Member { name: "atSet", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 336 },
    ] },
    Protocol { name: "Iterate", requires: &[], assoc: &[("Item", None)], ctor: false, line: 339, members: &[
        Member { name: "size", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 341 },
        Member { name: "nth", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 342 },
    ] },
    Protocol { name: "Length", requires: &[], assoc: &[], ctor: false, line: 345, members: &[
        Member { name: "length", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 346 },
    ] },
    Protocol { name: "Eq", requires: &[], assoc: &[], ctor: false, line: 349, members: &[
        Member { name: "eq", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 350 },
    ] },
    Protocol { name: "Ord", requires: &["Eq"], assoc: &[], ctor: false, line: 362, members: &[
        Member { name: "less", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 363 },
    ] },
    Protocol { name: "Add", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 370, members: &[
        Member { name: "add", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 373 },
    ] },
    Protocol { name: "Sub", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 377, members: &[
        Member { name: "sub", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 380 },
    ] },
    Protocol { name: "Mul", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 384, members: &[
        Member { name: "mul", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 387 },
    ] },
    Protocol { name: "FromString", requires: &[], assoc: &[], ctor: false, line: 391, members: &[
        Member { name: "fromString", recv: None, binder: &[], params: &[(Ty::Named("String"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 392 },
    ] },
    Protocol { name: "Bytes", requires: &[], assoc: &[], ctor: false, line: 395, members: &[
        Member { name: "bytes", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 396 },
        Member { name: "byteLength", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 397 },
    ] },
    Protocol { name: "FromNat", requires: &[], assoc: &[], ctor: false, line: 400, members: &[
        Member { name: "fromNat", recv: None, binder: &[], params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 401 },
    ] },
    Protocol { name: "Contains", requires: &[], assoc: &[("Key", None)], ctor: false, line: 404, members: &[
        Member { name: "has", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 406 },
    ] },
    Protocol { name: "Div", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 409, members: &[
        Member { name: "div", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 412 },
    ] },
    Protocol { name: "Rem", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 416, members: &[
        Member { name: "rem", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 419 },
    ] },
    Protocol { name: "BitAnd", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 423, members: &[
        Member { name: "bitAnd", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 426 },
    ] },
    Protocol { name: "BitOr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 430, members: &[
        Member { name: "bitOr", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 433 },
    ] },
    Protocol { name: "BitXor", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 437, members: &[
        Member { name: "bitXor", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 440 },
    ] },
    Protocol { name: "Shl", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 444, members: &[
        Member { name: "shl", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 447 },
    ] },
    Protocol { name: "Shr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 451, members: &[
        Member { name: "shr", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 454 },
    ] },
    Protocol { name: "Neg", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, line: 458, members: &[
        Member { name: "neg", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 460 },
    ] },
    Protocol { name: "BitNot", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, line: 464, members: &[
        Member { name: "bitNot", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 466 },
    ] },
    Protocol { name: "AddAssign", requires: &["Add"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 474, members: &[
        Member { name: "addAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 476 },
    ] },
    Protocol { name: "SubAssign", requires: &["Sub"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 480, members: &[
        Member { name: "subAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 482 },
    ] },
    Protocol { name: "MulAssign", requires: &["Mul"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 486, members: &[
        Member { name: "mulAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 488 },
    ] },
    Protocol { name: "DivAssign", requires: &["Div"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 492, members: &[
        Member { name: "divAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 494 },
    ] },
    Protocol { name: "RemAssign", requires: &["Rem"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 498, members: &[
        Member { name: "remAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 500 },
    ] },
    Protocol { name: "BitAndAssign", requires: &["BitAnd"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 504, members: &[
        Member { name: "bitAndAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 506 },
    ] },
    Protocol { name: "BitOrAssign", requires: &["BitOr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 510, members: &[
        Member { name: "bitOrAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 512 },
    ] },
    Protocol { name: "BitXorAssign", requires: &["BitXor"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 516, members: &[
        Member { name: "bitXorAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 518 },
    ] },
    Protocol { name: "ShlAssign", requires: &["Shl"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 522, members: &[
        Member { name: "shlAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 524 },
    ] },
    Protocol { name: "ShrAssign", requires: &["Shr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, line: 528, members: &[
        Member { name: "shrAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 530 },
    ] },
    Protocol { name: "NegAssign", requires: &["Neg"], assoc: &[], ctor: false, line: 534, members: &[
        Member { name: "negAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 535 },
    ] },
    Protocol { name: "BitNotAssign", requires: &["BitNot"], assoc: &[], ctor: false, line: 539, members: &[
        Member { name: "bitNotAssign", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 540 },
    ] },
    Protocol { name: "Num", requires: &["Ord", "Add", "Sub", "Mul", "Div", "Neg"], assoc: &[], ctor: false, line: 545, members: &[
    ] },
    Protocol { name: "Mappable", requires: &[], assoc: &[], ctor: true, line: 556, members: &[
        Member { name: "map", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 557 },
    ] },
    Protocol { name: "Filterable", requires: &[], assoc: &[], ctor: true, line: 560, members: &[
        Member { name: "filter", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 561 },
    ] },
    Protocol { name: "Foldable", requires: &[], assoc: &[], ctor: true, line: 564, members: &[
        Member { name: "fold", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Param("B"), Capability::Consume), (Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 565 },
    ] },
    Protocol { name: "Zip", requires: &[], assoc: &[], ctor: true, line: 568, members: &[
        Member { name: "wrap", recv: None, binder: &[("A", false, &[])], params: &[(Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 569 },
        Member { name: "zipWith", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[]), ("C", false, &[])], params: &[(Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), (Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 570 },
    ] },
    Protocol { name: "Chain", requires: &[], assoc: &[], ctor: true, line: 573, members: &[
        Member { name: "andThen", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 574 },
    ] },
    Protocol { name: "Traverse", requires: &[], assoc: &[], ctor: true, line: 577, members: &[
        Member { name: "traverse", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", true, &["Zip"]), ("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 578 },
    ] },
];

#[rustfmt::skip]
pub static OPERATORS: &[Operator] = &[
    Operator { sign: Sign::Bin(BinOp::Eq), protocol: "Eq", member: "eq", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::NotEq), protocol: "Eq", member: "eq", swap: false, negate: true, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Lt), protocol: "Ord", member: "less", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Gt), protocol: "Ord", member: "less", swap: true, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::LtEq), protocol: "Ord", member: "less", swap: true, negate: true, in_place: false },
    Operator { sign: Sign::Bin(BinOp::GtEq), protocol: "Ord", member: "less", swap: false, negate: true, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Add), protocol: "Add", member: "add", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Sub), protocol: "Sub", member: "sub", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Mul), protocol: "Mul", member: "mul", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Div), protocol: "Div", member: "div", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Rem), protocol: "Rem", member: "rem", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::BitAnd), protocol: "BitAnd", member: "bitAnd", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::BitOr), protocol: "BitOr", member: "bitOr", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::BitXor), protocol: "BitXor", member: "bitXor", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Shl), protocol: "Shl", member: "shl", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Shr), protocol: "Shr", member: "shr", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Un(UnOp::Neg), protocol: "Neg", member: "neg", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Un(UnOp::BitNot), protocol: "BitNot", member: "bitNot", swap: false, negate: false, in_place: false },
    Operator { sign: Sign::Bin(BinOp::Add), protocol: "AddAssign", member: "addAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Sub), protocol: "SubAssign", member: "subAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Mul), protocol: "MulAssign", member: "mulAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Div), protocol: "DivAssign", member: "divAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Rem), protocol: "RemAssign", member: "remAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::BitAnd), protocol: "BitAndAssign", member: "bitAndAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::BitOr), protocol: "BitOrAssign", member: "bitOrAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::BitXor), protocol: "BitXorAssign", member: "bitXorAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Shl), protocol: "ShlAssign", member: "shlAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Bin(BinOp::Shr), protocol: "ShrAssign", member: "shrAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Un(UnOp::Neg), protocol: "NegAssign", member: "negAssign", swap: false, negate: false, in_place: true },
    Operator { sign: Sign::Un(UnOp::BitNot), protocol: "BitNotAssign", member: "bitNotAssign", swap: false, negate: false, in_place: true },
];
