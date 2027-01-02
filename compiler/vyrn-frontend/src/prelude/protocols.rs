// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Operator, Protocol, Ty};
use crate::ast::{BinOp, Capability, Kind, Sign, Type, UnOp};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14870;

pub const COUNT: usize = 52;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", requires: &[], assoc: &[], ctor: false, implied: None, line: 315, members: &[
        Member { name: "release", doc: "", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 316 },
    ] },
    Protocol { name: "MustUse", requires: &[], assoc: &[], ctor: false, implied: None, line: 319, members: &[
    ] },
    Protocol { name: "Scoped", requires: &[], assoc: &[], ctor: false, implied: None, line: 321, members: &[
    ] },
    Protocol { name: "Show", requires: &[], assoc: &[], ctor: false, implied: Some(&["Show"]), line: 323, members: &[
        Member { name: "toString", doc: "The value as text, as `print` writes it.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Named("String"), result_cap: None, line: 325 },
    ] },
    Protocol { name: "Hashable", requires: &["Eq"], assoc: &[], ctor: false, implied: Some(&["Hashable"]), line: 348, members: &[
        Member { name: "hash", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 349 },
    ] },
    Protocol { name: "Fallible", requires: &[], assoc: &[("Output", None), ("Failure", None)], ctor: false, implied: None, line: 359, members: &[
        Member { name: "isSuccess", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 362 },
        Member { name: "success", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 363 },
        Member { name: "failure", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 364 },
        Member { name: "fail", doc: "", recv: None, binder: &[], params: &[("f", Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 365 },
    ] },
    Protocol { name: "Copy", requires: &[], assoc: &[], ctor: false, implied: None, line: 368, members: &[
        Member { name: "copy", doc: "A second value equal to this one. A later change of one does not change the other.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Implementer, result_cap: None, line: 371 },
    ] },
    Protocol { name: "Index", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 374, members: &[
        Member { name: "at", doc: "An element of an array by its index, or a value of a map by its key. `xs[i]` is the same call.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 379 },
    ] },
    Protocol { name: "IndexStore", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, implied: None, line: 382, members: &[
        Member { name: "atSet", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 385 },
    ] },
    Protocol { name: "Iterate", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 388, members: &[
        Member { name: "size", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 390 },
        Member { name: "nth", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("i", Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 391 },
    ] },
    Protocol { name: "Stream", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 396, members: &[
        Member { name: "next", doc: "The next value, or `None` at the end.", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Option(&Ty::Param("Item")), result_cap: None, line: 399 },
    ] },
    Protocol { name: "Length", requires: &[], assoc: &[], ctor: false, implied: None, line: 402, members: &[
        Member { name: "length", doc: "How many elements there are. For a map it is how many entries.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 404 },
    ] },
    Protocol { name: "Eq", requires: &[], assoc: &[], ctor: false, implied: Some(&["Eq"]), line: 407, members: &[
        Member { name: "eq", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 408 },
    ] },
    Protocol { name: "Ord", requires: &["Eq"], assoc: &[], ctor: false, implied: None, line: 421, members: &[
        Member { name: "less", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 422 },
    ] },
    Protocol { name: "Add", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 429, members: &[
        Member { name: "add", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 432 },
    ] },
    Protocol { name: "Sub", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 436, members: &[
        Member { name: "sub", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 439 },
    ] },
    Protocol { name: "Mul", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 443, members: &[
        Member { name: "mul", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 446 },
    ] },
    Protocol { name: "FromString", requires: &[], assoc: &[], ctor: false, implied: None, line: 450, members: &[
        Member { name: "fromString", doc: "", recv: None, binder: &[], params: &[("s", Ty::Named("String"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 451 },
    ] },
    Protocol { name: "Bytes", requires: &[], assoc: &[], ctor: false, implied: None, line: 454, members: &[
        Member { name: "bytes", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(&Ty::Of(Type::IntN { bits: 8, signed: false })), result_cap: None, line: 455 },
        Member { name: "byteLength", doc: "How many bytes the text takes as UTF-8. A letter such as `é` takes more than one byte. `charCount()` counts the characters.", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 458 },
    ] },
    Protocol { name: "FromNat", requires: &[], assoc: &[], ctor: false, implied: None, line: 461, members: &[
        Member { name: "fromNat", doc: "", recv: None, binder: &[], params: &[("n", Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 462 },
    ] },
    Protocol { name: "Contains", requires: &[], assoc: &[("Key", None)], ctor: false, implied: None, line: 465, members: &[
        Member { name: "has", doc: "Whether the map has an entry for the key.", recv: Some((Capability::Read, None)), binder: &[], params: &[("k", Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 468 },
    ] },
    Protocol { name: "Lanes", requires: &[], assoc: &[], ctor: false, implied: None, line: 471, members: &[
        Member { name: "turns", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 472 },
        Member { name: "jobs", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 473 },
    ] },
    Protocol { name: "FromItems", requires: &[], assoc: &[("Item", None)], ctor: false, implied: None, line: 476, members: &[
        Member { name: "fromItems", doc: "", recv: None, binder: &[("N", Kind::Const { bits: 32, signed: false }, &[])], params: &[("items", Ty::Inline { elem: &Ty::Param("Item"), len: "N" }, Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 478 },
    ] },
    Protocol { name: "FromArray", requires: &[], assoc: &[("Items", None)], ctor: false, implied: None, line: 481, members: &[
        Member { name: "fromArray", doc: "", recv: None, binder: &[], params: &[("items", Ty::Param("Items"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 483 },
    ] },
    Protocol { name: "Div", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 486, members: &[
        Member { name: "div", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 489 },
    ] },
    Protocol { name: "Rem", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 493, members: &[
        Member { name: "rem", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 496 },
    ] },
    Protocol { name: "BitAnd", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 500, members: &[
        Member { name: "bitAnd", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 503 },
    ] },
    Protocol { name: "BitOr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 507, members: &[
        Member { name: "bitOr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 510 },
    ] },
    Protocol { name: "BitXor", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 514, members: &[
        Member { name: "bitXor", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 517 },
    ] },
    Protocol { name: "Shl", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 521, members: &[
        Member { name: "shl", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 524 },
    ] },
    Protocol { name: "Shr", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 528, members: &[
        Member { name: "shr", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 531 },
    ] },
    Protocol { name: "Neg", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 535, members: &[
        Member { name: "neg", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 537 },
    ] },
    Protocol { name: "BitNot", requires: &[], assoc: &[("Output", Some(Ty::Implementer))], ctor: false, implied: None, line: 541, members: &[
        Member { name: "bitNot", doc: "", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 543 },
    ] },
    Protocol { name: "AddAssign", requires: &["Add"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 551, members: &[
        Member { name: "addAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 553 },
    ] },
    Protocol { name: "SubAssign", requires: &["Sub"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 557, members: &[
        Member { name: "subAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 559 },
    ] },
    Protocol { name: "MulAssign", requires: &["Mul"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 563, members: &[
        Member { name: "mulAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 565 },
    ] },
    Protocol { name: "DivAssign", requires: &["Div"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 569, members: &[
        Member { name: "divAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 571 },
    ] },
    Protocol { name: "RemAssign", requires: &["Rem"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 575, members: &[
        Member { name: "remAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 577 },
    ] },
    Protocol { name: "BitAndAssign", requires: &["BitAnd"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 581, members: &[
        Member { name: "bitAndAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 583 },
    ] },
    Protocol { name: "BitOrAssign", requires: &["BitOr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 587, members: &[
        Member { name: "bitOrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 589 },
    ] },
    Protocol { name: "BitXorAssign", requires: &["BitXor"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 593, members: &[
        Member { name: "bitXorAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 595 },
    ] },
    Protocol { name: "ShlAssign", requires: &["Shl"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 599, members: &[
        Member { name: "shlAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 601 },
    ] },
    Protocol { name: "ShrAssign", requires: &["Shr"], assoc: &[("Other", Some(Ty::Implementer))], ctor: false, implied: None, line: 605, members: &[
        Member { name: "shrAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[("other", Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Unit), result_cap: None, line: 607 },
    ] },
    Protocol { name: "NegAssign", requires: &["Neg"], assoc: &[], ctor: false, implied: None, line: 611, members: &[
        Member { name: "negAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 612 },
    ] },
    Protocol { name: "BitNotAssign", requires: &["BitNot"], assoc: &[], ctor: false, implied: None, line: 616, members: &[
        Member { name: "bitNotAssign", doc: "", recv: Some((Capability::Modify, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 617 },
    ] },
    Protocol { name: "Num", requires: &["Ord", "Add", "Sub", "Mul", "Div", "Neg"], assoc: &[], ctor: false, implied: None, line: 622, members: &[
    ] },
    Protocol { name: "Mappable", requires: &[], assoc: &[], ctor: true, implied: None, line: 633, members: &[
        Member { name: "map", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 634 },
    ] },
    Protocol { name: "Filterable", requires: &[], assoc: &[], ctor: true, implied: None, line: 637, members: &[
        Member { name: "filter", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[])], params: &[("keep", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 638 },
    ] },
    Protocol { name: "Foldable", requires: &[], assoc: &[], ctor: true, implied: None, line: 641, members: &[
        Member { name: "fold", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("init", Ty::Param("B"), Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 642 },
    ] },
    Protocol { name: "Zip", requires: &[], assoc: &[], ctor: true, implied: None, line: 645, members: &[
        Member { name: "wrap", doc: "", recv: None, binder: &[("A", Kind::Type, &[])], params: &[("x", Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 646 },
        Member { name: "zipWith", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[]), ("C", Kind::Type, &[])], params: &[("other", Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), ("f", Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 647 },
    ] },
    Protocol { name: "Chain", requires: &[], assoc: &[], ctor: true, implied: None, line: 650, members: &[
        Member { name: "andThen", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 651 },
    ] },
    Protocol { name: "Traverse", requires: &[], assoc: &[], ctor: true, implied: None, line: 654, members: &[
        Member { name: "traverse", doc: "", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", Kind::Ctor, &["Zip"]), ("A", Kind::Type, &[]), ("B", Kind::Type, &[])], params: &[("f", Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 655 },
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
