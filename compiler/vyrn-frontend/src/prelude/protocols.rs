// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14114;

pub const COUNT: usize = 26;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], ctor: false, line: 295, members: &[
        Member { name: "release", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 296 },
    ] },
    Protocol { name: "MustUse", assoc: &[], ctor: false, line: 299, members: &[
    ] },
    Protocol { name: "Scoped", assoc: &[], ctor: false, line: 301, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], ctor: false, line: 303, members: &[
        Member { name: "toString", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 304 },
    ] },
    Protocol { name: "Hashable", assoc: &[], ctor: false, line: 307, members: &[
        Member { name: "hash", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 308 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output", "Failure"], ctor: false, line: 311, members: &[
        Member { name: "isSuccess", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 314 },
        Member { name: "success", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 315 },
        Member { name: "failure", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 316 },
        Member { name: "fail", recv: None, binder: &[], params: &[(Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 317 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], ctor: false, line: 320, members: &[
        Member { name: "copy", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 322 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], ctor: false, line: 325, members: &[
        Member { name: "at", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 328 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], ctor: false, line: 331, members: &[
        Member { name: "atSet", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 334 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], ctor: false, line: 337, members: &[
        Member { name: "size", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 339 },
        Member { name: "nth", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 340 },
    ] },
    Protocol { name: "Length", assoc: &[], ctor: false, line: 343, members: &[
        Member { name: "length", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 344 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], ctor: false, line: 347, members: &[
        Member { name: "eq", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 349 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], ctor: false, line: 352, members: &[
        Member { name: "less", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 354 },
    ] },
    Protocol { name: "Num", assoc: &[], ctor: false, line: 357, members: &[
    ] },
    Protocol { name: "Add", assoc: &["Other"], ctor: false, line: 359, members: &[
        Member { name: "add", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 361 },
    ] },
    Protocol { name: "Mul", assoc: &["Other"], ctor: false, line: 364, members: &[
        Member { name: "mul", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 366 },
    ] },
    Protocol { name: "FromString", assoc: &[], ctor: false, line: 369, members: &[
        Member { name: "fromString", recv: None, binder: &[], params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 370 },
    ] },
    Protocol { name: "Bytes", assoc: &[], ctor: false, line: 373, members: &[
        Member { name: "bytes", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 374 },
        Member { name: "byteLength", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 375 },
    ] },
    Protocol { name: "FromNat", assoc: &[], ctor: false, line: 378, members: &[
        Member { name: "fromNat", recv: None, binder: &[], params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 379 },
    ] },
    Protocol { name: "Contains", assoc: &["Key"], ctor: false, line: 382, members: &[
        Member { name: "has", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 384 },
    ] },
    Protocol { name: "Mappable", assoc: &[], ctor: true, line: 391, members: &[
        Member { name: "map", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 392 },
    ] },
    Protocol { name: "Filterable", assoc: &[], ctor: true, line: 395, members: &[
        Member { name: "filter", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 396 },
    ] },
    Protocol { name: "Foldable", assoc: &[], ctor: true, line: 399, members: &[
        Member { name: "fold", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Param("B"), Capability::Consume), (Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 400 },
    ] },
    Protocol { name: "Zip", assoc: &[], ctor: true, line: 403, members: &[
        Member { name: "wrap", recv: None, binder: &[("A", false, &[])], params: &[(Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 404 },
        Member { name: "zipWith", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[]), ("C", false, &[])], params: &[(Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), (Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 405 },
    ] },
    Protocol { name: "Chain", assoc: &[], ctor: true, line: 408, members: &[
        Member { name: "andThen", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 409 },
    ] },
    Protocol { name: "Traverse", assoc: &[], ctor: true, line: 412, members: &[
        Member { name: "traverse", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", true, &["Zip"]), ("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 413 },
    ] },
];
