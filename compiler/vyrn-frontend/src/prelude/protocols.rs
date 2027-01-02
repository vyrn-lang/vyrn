// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Operator, Protocol, Ty};
use crate::ast::{BinOp, Capability, Kind, Sign, Type, UnOp};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 15229;

pub const COUNT: usize = 52;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", requires: &[], assoc: &[], ctor: false, implied: None, line: 320, members: &[
        Member { name: "release", doc: "", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 321 },
    ] },
    Protocol { name: "MustUse", requires: &[], assoc: &[], ctor: false, implied: None, line: 324, members: &[
    ] },
    Protocol { name: "Scoped", requires: &[], assoc: &[], ctor: false, implied: None, line: 326, members: &[
    ] },
    Protocol { name: "Show", requires: &[], assoc: &[], ctor: false, implied: Some(&["Show"]), line: 328, members: &[
        Member { name: "toString", doc: "The value as text, as `print` writes it.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Named("String"), result_cap: None, line: 330 },
    ] },
    Protocol { name: "Hashable", requires: &["Eq"], assoc: &[], ctor: false, implied: Some(&["Hashable"]), line: 353, members: &[
        Member { name: "hash", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 354 },
    ] },
    Protocol { name: "Fallible", requires: &[], assoc: &[("Output", None), ("Failure", None)], ctor: false, implied: None, line: 364, members: &[
        Member { name: "isSuccess", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 367 },
        Member { name: "success", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 368 },
        Member { name: "failure", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 369 },
        Member { name: "fail", doc: "", recv: None, binder: &[], params: &[("f", Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 370 },
    ] },
    Protocol { name: "Copy", requires: &[], assoc: &[], ctor: false, implied: None, line: 373, members: &[
        Member { name: "copy", doc: "A second value equal to this one. A later change of one does not change the other.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Implementer, result_cap: None, line: 376 },
    ] },
    Protocol { name: "Index", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 379, members: &[
        Member { name: "at", doc: "An element of an array by its index, or a value of a map by its key. `xs[i]` is the same call.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 384 },
    ] },
    Protocol { name: "IndexStore", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 387, members: &[
        Member { name: "atSet", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 390 },
    ] },
    Protocol { name: "Iterate", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 393, members: &[
        Member { name: "size", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 395 },
        Member { name: "nth", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("i", Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 396 },
    ] },
    Protocol { name: "Length", requires: &[], assoc: &[], ctor: false, implied: None, line: 399, members: &[
        Member { name: "length", doc: "How many elements there are. For a map it is how many entries.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 401 },
    ] },
    Protocol { name: "Eq", requires: &[], assoc: &[], ctor: false, implied: Some(&["Eq"]), line: 404, members: &[
        Member { name: "eq", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 405 },
    ] },
    Protocol { name: "Ord", requires: &["Eq"], assoc: &[], ctor: false, implied: None, line: 418, members: &[
        Member { name: "less", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 419 },
    ] },
    Protocol { name: "Add", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 426, members: &[
        Member { name: "add", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 429 },
    ] },
    Protocol { name: "Sub", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 433, members: &[
        Member { name: "sub", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 436 },
    ] },
    Protocol { name: "Mul", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 440, members: &[
        Member { name: "mul", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 443 },
    ] },
    Protocol { name: "FromString", requires: &[], assoc: &[], ctor: false, implied: None, line: 447, members: &[
        Member { name: "fromString", doc: "", recv: None, binder: &[], params: &[("s", Ty::Named("String"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 448 },
    ] },
    Protocol { name: "Bytes", requires: &[], assoc: &[], ctor: false, implied: None, line: 451, members: &[
        Member { name: "bytes", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(&Ty::Of(Type::IntN { bits: 8, signed: false })), result_cap: None, line: 452 },
        Member { name: "byteLength", doc: "How many bytes the text takes as UTF-8. A letter such as `é` takes more than one byte. `charCount()` counts the characters.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 455 },
    ] },
    Protocol { name: "FromNat", requires: &[], assoc: &[], ctor: false, implied: None, line: 458, members: &[
        Member { name: "fromNat", doc: "", recv: None, binder: &[], params: &[("n", Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 459 },
    ] },
    Protocol { name: "Contains", requires: &[], assoc: &[("Key", None)], ctor: false, implied: None, line: 462, members: &[
        Member { name: "has", doc: "Whether the map has an entry for the key.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 465 },
    ] },
    Protocol { name: "Lanes", requires: &[], assoc: &[], ctor: false, implied: None, line: 468, members: &[
        Member { name: "turns", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 469 },
        Member { name: "jobs", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 470 },
    ] },
    Protocol { name: "FromItems", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 473, members: &[
        Member { name: "fromItems", doc: "", recv: None, binder: &[("N", Kind::Const { bits: 32, signed: false }, &[])], params: &[("items", Ty::Inline { elem: &Ty::Param("Item"), len: "N" }, Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 475 },
    ] },
    Protocol { name: "FromArray", requires: &[], assoc: &[("Items", None)], ctor: false, implied: None, line: 478, members: &[
        Member { name: "fromArray", doc: "", recv: None, binder: &[], params: &[("items", Ty::Param("Items"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 480 },
    ] },
    Protocol { name: "Div", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 483, members: &[
        Member { name: "div", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 486 },
    ] },
    Protocol { name: "Rem", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 490, members: &[
        Member { name: "rem", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 493 },
    ] },
    Protocol { name: "BitAnd", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 497, members: &[
        Member { name: "bitAnd", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 500 },
    ] },
    Protocol { name: "BitOr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 504, members: &[
        Member { name: "bitOr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 507 },
    ] },
    Protocol { name: "BitXor", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 511, members: &[
        Member { name: "bitXor", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 514 },
    ] },
    Protocol { name: "Shl", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 518, members: &[
        Member { name: "shl", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 521 },
    ] },
    Protocol { name: "Shr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 525, members: &[
        Member { name: "shr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 528 },
    ] },
    Protocol { name: "Neg", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 532, members: &[
        Member { name: "neg", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 534 },
    ] },
    Protocol { name: "BitNot", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 538, members: &[
        Member { name: "bitNot", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 540 },
    ] },
    Protocol { name: "AddAssign", requires: &["Add"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 548, members: &[
        Member { name: "addAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 550 },
    ] },
    Protocol { name: "SubAssign", requires: &["Sub"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 554, members: &[
        Member { name: "subAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 556 },
    ] },
    Protocol { name: "MulAssign", requires: &["Mul"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 560, members: &[
        Member { name: "mulAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 562 },
    ] },
    Protocol { name: "DivAssign", requires: &["Div"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 566, members: &[
        Member { name: "divAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 568 },
    ] },
    Protocol { name: "RemAssign", requires: &["Rem"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 572, members: &[
        Member { name: "remAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 574 },
    ] },
    Protocol { name: "BitAndAssign", requires: &["BitAnd"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 578, members: &[
        Member { name: "bitAndAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 580 },
    ] },
    Protocol { name: "BitOrAssign", requires: &["BitOr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 584, members: &[
        Member { name: "bitOrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 586 },
    ] },
    Protocol { name: "BitXorAssign", requires: &["BitXor"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 590, members: &[
        Member { name: "bitXorAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 592 },
    ] },
    Protocol { name: "ShlAssign", requires: &["Shl"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 596, members: &[
        Member { name: "shlAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 598 },
    ] },
    Protocol { name: "ShrAssign", requires: &["Shr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 602, members: &[
        Member { name: "shrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 604 },
    ] },
    Protocol { name: "NegAssign", requires: &["Neg"], assoc: &[], ctor: false, implied: None, line: 608, members: &[
        Member { name: "negAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 609 },
    ] },
    Protocol { name: "BitNotAssign", requires: &["BitNot"], assoc: &[], ctor: false, implied: None, line: 613, members: &[
        Member { name: "bitNotAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 614 },
    ] },
    Protocol { name: "Num", requires: &["Ord", "Add", "Sub", "Mul", "Div", "Neg"], assoc: &[], ctor: false, implied: None, line: 619, members: &[
    ] },
    Protocol { name: "Mappable", requires: &[], assoc: &[], ctor: true, implied: None, line: 630, members: &[
        Member { name: "map", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 631 },
    ] },
    Protocol { name: "Filterable", requires: &[], assoc: &[], ctor: true, implied: None, line: 634, members: &[
        Member { name: "filter", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[])], params: &[("keep", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 635 },
    ] },
    Protocol { name: "Foldable", requires: &[], assoc: &[], ctor: true, implied: None, line: 638, members: &[
        Member { name: "fold", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("init", Ty::Param("B"), Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 639 },
    ] },
    Protocol { name: "Zip", requires: &[], assoc: &[], ctor: true, implied: None, line: 642, members: &[
        Member { name: "wrap", doc: "", recv: None, binder: &[("A", Kind::Type, &[])], params: &[("x", Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 643 },
        Member { name: "zipWith", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[]), ("C", Kind::Type, &[])], params: &[("other", Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 644 },
    ] },
    Protocol { name: "Chain", requires: &[], assoc: &[], ctor: true, implied: None, line: 647, members: &[
        Member { name: "andThen", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 648 },
    ] },
    Protocol { name: "Traverse", requires: &[], assoc: &[], ctor: true, implied: None, line: 651, members: &[
        Member { name: "traverse", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", Kind::Ctor, &["Zip"]), ("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 652 },
    ] },
    Protocol { name: "GetOrInsert", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 655, members: &[
        Member { name: "getOrInsert", doc: "The value at `k`, which the call may change in place. A key that is not there is added first, with the value `missing`.", recv: Some((Capability::Modify, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read), ("missing", Ty::Param("Item"), Capability::Consume)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 660 },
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
