// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14029;

pub const COUNT: usize = 17;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 294, members: &[
        Member { name: "release", recv: Some(Capability::Consume), params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 295 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 298, members: &[
    ] },
    Protocol { name: "Scoped", assoc: &[], line: 300, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 302, members: &[
        Member { name: "toString", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 303 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 306, members: &[
        Member { name: "hash", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 307 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 310, members: &[
        Member { name: "isSuccess", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 312 },
        Member { name: "success", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Output"), result_cap: None, line: 313 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 316, members: &[
        Member { name: "copy", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 318 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 321, members: &[
        Member { name: "at", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 324 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 327, members: &[
        Member { name: "atSet", recv: Some(Capability::Modify), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 330 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 333, members: &[
        Member { name: "size", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 335 },
        Member { name: "nth", recv: Some(Capability::Read), params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 336 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 339, members: &[
        Member { name: "length", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 340 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 343, members: &[
        Member { name: "eq", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 345 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 348, members: &[
        Member { name: "less", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 350 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 353, members: &[
    ] },
    Protocol { name: "Concat", assoc: &["Other"], line: 355, members: &[
        Member { name: "concat", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 357 },
    ] },
    Protocol { name: "FromString", assoc: &[], line: 360, members: &[
        Member { name: "fromString", recv: None, params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 361 },
    ] },
    Protocol { name: "Bytes", assoc: &[], line: 364, members: &[
        Member { name: "bytes", recv: Some(Capability::Read), params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 365 },
        Member { name: "byteLength", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 366 },
    ] },
];
