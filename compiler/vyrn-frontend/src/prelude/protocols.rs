// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13801;

pub const COUNT: usize = 19;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 290, members: &[
        Member { name: "release", recv: Some((Capability::Consume, None)), binder: &[], params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 291 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 294, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 296, members: &[
        Member { name: "toString", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 297 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 300, members: &[
        Member { name: "hash", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 301 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 304, members: &[
        Member { name: "isSuccess", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 306 },
        Member { name: "success", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Output"), result_cap: None, line: 307 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 310, members: &[
        Member { name: "copy", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 312 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 315, members: &[
        Member { name: "at", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 318 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 321, members: &[
        Member { name: "atSet", recv: Some((Capability::Modify, None)), binder: &[], params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 324 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 327, members: &[
        Member { name: "size", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 329 },
        Member { name: "nth", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 330 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 333, members: &[
        Member { name: "length", recv: Some((Capability::Read, None)), binder: &[], params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 334 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 337, members: &[
        Member { name: "eq", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 339 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 342, members: &[
        Member { name: "less", recv: Some((Capability::Read, None)), binder: &[], params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 344 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 347, members: &[
    ] },
    Protocol { name: "Mappable", assoc: &[], line: 358, members: &[
        Member { name: "map", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 359 },
    ] },
    Protocol { name: "Filterable", assoc: &[], line: 362, members: &[
        Member { name: "filter", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::Of(Type::Bool) }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 363 },
    ] },
    Protocol { name: "Foldable", assoc: &[], line: 366, members: &[
        Member { name: "fold", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Param("B"), Capability::Consume), (Ty::Fn { params: &[Ty::Param("B"), Ty::Param("A")], ret: &Ty::Param("B") }, Capability::Read)], ret: Ty::Param("B"), result_cap: None, line: 367 },
    ] },
    Protocol { name: "Zip", assoc: &[], line: 370, members: &[
        Member { name: "wrap", recv: None, binder: &[("A", false, &[])], params: &[(Ty::Param("A"), Capability::Consume)], ret: Ty::App { head: "Self", args: &[Ty::Param("A")] }, result_cap: None, line: 371 },
        Member { name: "zipWith", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[]), ("C", false, &[])], params: &[(Ty::App { head: "Self", args: &[Ty::Param("B")] }, Capability::Consume), (Ty::Fn { params: &[Ty::Param("A"), Ty::Param("B")], ret: &Ty::Param("C") }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("C")] }, result_cap: None, line: 372 },
    ] },
    Protocol { name: "Chain", assoc: &[], line: 375, members: &[
        Member { name: "andThen", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "Self", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "Self", args: &[Ty::Param("B")] }, result_cap: None, line: 376 },
    ] },
    Protocol { name: "Traverse", assoc: &[], line: 379, members: &[
        Member { name: "traverse", recv: Some((Capability::Consume, Some(Ty::App { head: "Self", args: &[Ty::Param("A")] }))), binder: &[("G", true, &["Zip"]), ("A", false, &[]), ("B", false, &[])], params: &[(Ty::Fn { params: &[Ty::Param("A")], ret: &Ty::App { head: "G", args: &[Ty::Param("B")] } }, Capability::Read)], ret: Ty::App { head: "G", args: &[Ty::App { head: "Self", args: &[Ty::Param("B")] }] }, result_cap: None, line: 380 },
    ] },
];
