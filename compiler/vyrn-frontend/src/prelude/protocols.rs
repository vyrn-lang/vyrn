// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 11758;

pub const COUNT: usize = 27;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", requires: &[], assoc: &[], ctor: false, line: 247, members: &[
        Member { name: "release", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 248 },
    ] },
    Protocol { name: "MustUse", requires: &[], assoc: &[], ctor: false, line: 251, members: &[
    ] },
    Protocol { name: "Scoped", requires: &[], assoc: &[], ctor: false, line: 253, members: &[
    ] },
    Protocol { name: "Show", requires: &[], assoc: &[], ctor: false, line: 255, members: &[
        Member { name: "toString", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Named("String"), result_cap: None, line: 256 },
    ] },
    Protocol { name: "Hashable", requires: &[], assoc: &[], ctor: false, line: 259, members: &[
        Member { name: "hash", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 260 },
    ] },
    Protocol { name: "Fallible", requires: &[], assoc: &[("Output", None), ("Failure", None)], ctor: false, line: 269, members: &[
        Member { name: "isSuccess", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 272 },
        Member { name: "success", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 273 },
        Member { name: "failure", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 274 },
        Member { name: "fail", recv: None, binder: &[], params: &[(Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 275 },
    ] },
    Protocol { name: "Copy", requires: &[], assoc: &[], ctor: false, line: 278, members: &[
        Member { name: "copy", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Implementer, result_cap: None, line: 279 },
    ] },
    Protocol { name: "Index", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, line: 282, members: &[
        Member { name: "at", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 285 },
    ] },
    Protocol { name: "IndexStore", requires: &[], assoc: &[("Key", None), ("Item", None)], ctor: false, line: 288, members: &[
        Member { name: "atSet", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 291 },
    ] },
    Protocol { name: "Iterate", requires: &[], assoc: &[("Item", None)], ctor: false, line: 294, members: &[
        Member { name: "size", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 296 },
        Member { name: "nth", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 297 },
    ] },
    Protocol { name: "Length", requires: &[], assoc: &[], ctor: false, line: 300, members: &[
        Member { name: "length", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 301 },
    ] },
    Protocol { name: "Eq", requires: &[], assoc: &[], ctor: false, line: 304, members: &[
        Member { name: "eq", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 305 },
    ] },
    Protocol { name: "Ord", requires: &["Eq"], assoc: &[], ctor: false, line: 315, members: &[
        Member { name: "less", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Implementer, Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 316 },
    ] },
    Protocol { name: "Num", requires: &["Ord"], assoc: &[], ctor: false, line: 319, members: &[
    ] },
    Protocol { name: "Add", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 321, members: &[
        Member { name: "add", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 324 },
    ] },
    Protocol { name: "Sub", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 327, members: &[
        Member { name: "sub", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 330 },
    ] },
    Protocol { name: "Mul", requires: &[], assoc: &[("Other", Some(Ty::Implementer)), ("Output", Some(Ty::Implementer))], ctor: false, line: 333, members: &[
        Member { name: "mul", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Output"), result_cap: None, line: 336 },
    ] },
    Protocol { name: "FromString", requires: &[], assoc: &[], ctor: false, line: 339, members: &[
        Member { name: "fromString", recv: None, binder: &[], params: &[(Ty::Named("String"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 340 },
    ] },
    Protocol { name: "Bytes", requires: &[], assoc: &[], ctor: false, line: 343, members: &[
        Member { name: "bytes", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 344 },
        Member { name: "byteLength", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 345 },
    ] },
    Protocol { name: "FromNat", requires: &[], assoc: &[], ctor: false, line: 348, members: &[
        Member { name: "fromNat", recv: None, binder: &[], params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 349 },
    ] },
    Protocol { name: "Contains", requires: &[], assoc: &[("Key", None)], ctor: false, line: 352, members: &[
        Member { name: "has", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 354 },
    ] },
    Protocol { name: "Mappable", requires: &[], assoc: &[], ctor: true, line: 366, members: &[
        Member { name: "map", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 367 },
    ] },
    Protocol { name: "Filterable", requires: &[], assoc: &[], ctor: true, line: 370, members: &[
        Member { name: "filter", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 371 },
    ] },
    Protocol { name: "Foldable", requires: &[], assoc: &[], ctor: true, line: 374, members: &[
        Member { name: "fold", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Param("B"), Capability::Consume), (Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 375 },
    ] },
    Protocol { name: "Zip", requires: &[], assoc: &[], ctor: true, line: 378, members: &[
        Member { name: "wrap", recv: None, binder: &[("A", false, &[])], params: &[(Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 379 },
        Member { name: "zipWith", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[]), ("C", false, &[])], params: &[(Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), (Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 380 },
    ] },
    Protocol { name: "Chain", requires: &[], assoc: &[], ctor: true, line: 383, members: &[
        Member { name: "andThen", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 384 },
    ] },
    Protocol { name: "Traverse", requires: &[], assoc: &[], ctor: true, line: 387, members: &[
        Member { name: "traverse", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", true, &["Zip"]), ("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 388 },
    ] },
];
