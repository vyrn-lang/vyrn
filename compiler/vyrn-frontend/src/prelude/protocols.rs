// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Operator, Protocol, Ty};
use crate::ast::{BinOp, Capability, Kind, Sign, Type, UnOp};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14978;

pub const COUNT: usize = 51;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", requires: &[], assoc: &[], ctor: false, implied: None, line: 317, members: &[
        Member { name: "release", doc: "", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 318 },
    ] },
    Protocol { name: "MustUse", requires: &[], assoc: &[], ctor: false, implied: None, line: 321, members: &[
    ] },
    Protocol { name: "Scoped", requires: &[], assoc: &[], ctor: false, implied: None, line: 323, members: &[
    ] },
    Protocol { name: "Show", requires: &[], assoc: &[], ctor: false, implied: Some(&["Show"]), line: 325, members: &[
        Member { name: "toString", doc: "The value as text, as `print` writes it.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Named("String"), result_cap: None, line: 327 },
    ] },
    Protocol { name: "Hashable", requires: &["Eq"], assoc: &[], ctor: false, implied: Some(&["Hashable"]), line: 350, members: &[
        Member { name: "hash", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 351 },
    ] },
    Protocol { name: "Fallible", requires: &[], assoc: &[("Output", None), ("Failure", None)], ctor: false, implied: None, line: 361, members: &[
        Member { name: "isSuccess", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 364 },
        Member { name: "success", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 365 },
        Member { name: "failure", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 366 },
        Member { name: "fail", doc: "", recv: None, binder: &[], params: &[("f", Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 367 },
    ] },
    Protocol { name: "Copy", requires: &[], assoc: &[], ctor: false, implied: None, line: 370, members: &[
        Member { name: "copy", doc: "A second value equal to this one. A later change of one does not change the other.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Implementer, result_cap: None, line: 373 },
    ] },
    Protocol { name: "Index", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 376, members: &[
        Member { name: "at", doc: "An element of an array by its index, or a value of a map by its key. `xs[i]` is the same call.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 381 },
    ] },
    Protocol { name: "IndexStore", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 384, members: &[
        Member { name: "atSet", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 387 },
    ] },
    Protocol { name: "Iterate", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 390, members: &[
        Member { name: "size", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 392 },
        Member { name: "nth", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("i", Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 393 },
    ] },
    Protocol { name: "Length", requires: &[], assoc: &[], ctor: false, implied: None, line: 396, members: &[
        Member { name: "length", doc: "How many elements there are. For a map it is how many entries.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 398 },
    ] },
    Protocol { name: "Eq", requires: &[], assoc: &[], ctor: false, implied: Some(&["Eq"]), line: 401, members: &[
        Member { name: "eq", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 402 },
    ] },
    Protocol { name: "Ord", requires: &["Eq"], assoc: &[], ctor: false, implied: None, line: 415, members: &[
        Member { name: "less", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 416 },
    ] },
    Protocol { name: "Add", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 423, members: &[
        Member { name: "add", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 426 },
    ] },
    Protocol { name: "Sub", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 430, members: &[
        Member { name: "sub", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 433 },
    ] },
    Protocol { name: "Mul", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 437, members: &[
        Member { name: "mul", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 440 },
    ] },
    Protocol { name: "FromString", requires: &[], assoc: &[], ctor: false, implied: None, line: 444, members: &[
        Member { name: "fromString", doc: "", recv: None, binder: &[], params: &[("s", Ty::Named("String"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 445 },
    ] },
    Protocol { name: "Bytes", requires: &[], assoc: &[], ctor: false, implied: None, line: 448, members: &[
        Member { name: "bytes", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(&Ty::Of(Type::IntN { bits: 8, signed: false })), result_cap: None, line: 449 },
        Member { name: "byteLength", doc: "How many bytes the text takes as UTF-8. A letter such as `é` takes more than one byte. `charCount()` counts the characters.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 452 },
    ] },
    Protocol { name: "FromNat", requires: &[], assoc: &[], ctor: false, implied: None, line: 455, members: &[
        Member { name: "fromNat", doc: "", recv: None, binder: &[], params: &[("n", Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 456 },
    ] },
    Protocol { name: "Contains", requires: &[], assoc: &[("Key", None)], ctor: false, implied: None, line: 459, members: &[
        Member { name: "has", doc: "Whether the map has an entry for the key.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 462 },
    ] },
    Protocol { name: "Lanes", requires: &[], assoc: &[], ctor: false, implied: None, line: 465, members: &[
        Member { name: "turns", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 466 },
        Member { name: "jobs", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 467 },
    ] },
    Protocol { name: "FromItems", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 470, members: &[
        Member { name: "fromItems", doc: "", recv: None, binder: &[("N", Kind::Const { bits: 32, signed: false }, &[])], params: &[("items", Ty::Inline { elem: &Ty::Param("Item"), len: "N" }, Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 472 },
    ] },
    Protocol { name: "Div", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 475, members: &[
        Member { name: "div", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 478 },
    ] },
    Protocol { name: "Rem", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 482, members: &[
        Member { name: "rem", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 485 },
    ] },
    Protocol { name: "BitAnd", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 489, members: &[
        Member { name: "bitAnd", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 492 },
    ] },
    Protocol { name: "BitOr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 496, members: &[
        Member { name: "bitOr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 499 },
    ] },
    Protocol { name: "BitXor", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 503, members: &[
        Member { name: "bitXor", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 506 },
    ] },
    Protocol { name: "Shl", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 510, members: &[
        Member { name: "shl", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 513 },
    ] },
    Protocol { name: "Shr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 517, members: &[
        Member { name: "shr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 520 },
    ] },
    Protocol { name: "Neg", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 524, members: &[
        Member { name: "neg", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 526 },
    ] },
    Protocol { name: "BitNot", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 530, members: &[
        Member { name: "bitNot", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 532 },
    ] },
    Protocol { name: "AddAssign", requires: &["Add"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 540, members: &[
        Member { name: "addAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 542 },
    ] },
    Protocol { name: "SubAssign", requires: &["Sub"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 546, members: &[
        Member { name: "subAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 548 },
    ] },
    Protocol { name: "MulAssign", requires: &["Mul"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 552, members: &[
        Member { name: "mulAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 554 },
    ] },
    Protocol { name: "DivAssign", requires: &["Div"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 558, members: &[
        Member { name: "divAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 560 },
    ] },
    Protocol { name: "RemAssign", requires: &["Rem"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 564, members: &[
        Member { name: "remAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 566 },
    ] },
    Protocol { name: "BitAndAssign", requires: &["BitAnd"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 570, members: &[
        Member { name: "bitAndAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 572 },
    ] },
    Protocol { name: "BitOrAssign", requires: &["BitOr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 576, members: &[
        Member { name: "bitOrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 578 },
    ] },
    Protocol { name: "BitXorAssign", requires: &["BitXor"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 582, members: &[
        Member { name: "bitXorAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 584 },
    ] },
    Protocol { name: "ShlAssign", requires: &["Shl"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 588, members: &[
        Member { name: "shlAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 590 },
    ] },
    Protocol { name: "ShrAssign", requires: &["Shr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 594, members: &[
        Member { name: "shrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 596 },
    ] },
    Protocol { name: "NegAssign", requires: &["Neg"], assoc: &[], ctor: false, implied: None, line: 600, members: &[
        Member { name: "negAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 601 },
    ] },
    Protocol { name: "BitNotAssign", requires: &["BitNot"], assoc: &[], ctor: false, implied: None, line: 605, members: &[
        Member { name: "bitNotAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 606 },
    ] },
    Protocol { name: "Num", requires: &["Ord", "Add", "Sub", "Mul", "Div", "Neg"], assoc: &[], ctor: false, implied: None, line: 611, members: &[
    ] },
    Protocol { name: "Mappable", requires: &[], assoc: &[], ctor: true, implied: None, line: 622, members: &[
        Member { name: "map", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 623 },
    ] },
    Protocol { name: "Filterable", requires: &[], assoc: &[], ctor: true, implied: None, line: 626, members: &[
        Member { name: "filter", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[])], params: &[("keep", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 627 },
    ] },
    Protocol { name: "Foldable", requires: &[], assoc: &[], ctor: true, implied: None, line: 630, members: &[
        Member { name: "fold", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("init", Ty::Param("B"), Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 631 },
    ] },
    Protocol { name: "Zip", requires: &[], assoc: &[], ctor: true, implied: None, line: 634, members: &[
        Member { name: "wrap", doc: "", recv: None, binder: &[("A", Kind::Type, &[])], params: &[("x", Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 635 },
        Member { name: "zipWith", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[]), ("C", Kind::Type, &[])], params: &[("other", Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 636 },
    ] },
    Protocol { name: "Chain", requires: &[], assoc: &[], ctor: true, implied: None, line: 639, members: &[
        Member { name: "andThen", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 640 },
    ] },
    Protocol { name: "Traverse", requires: &[], assoc: &[], ctor: true, implied: None, line: 643, members: &[
        Member { name: "traverse", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", Kind::Ctor, &["Zip"]), ("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 644 },
    ] },
    Protocol { name: "GetOrInsert", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 643, members: &[
        Member { name: "getOrInsert", doc: "The value at `k`, which the call may change in place. A key that is not there is added first, with the value `missing`.", recv: Some((Capability::Modify, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read), ("missing", Ty::Param("Item"), Capability::Consume)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 648 },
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
