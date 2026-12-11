// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13849;

pub const COUNT: usize = 17;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 291, members: &[
        Member { name: "release", recv: Some(Capability::Consume), params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 292 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 295, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 297, members: &[
        Member { name: "toString", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 298 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 301, members: &[
        Member { name: "hash", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 302 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 305, members: &[
        Member { name: "isSuccess", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 307 },
        Member { name: "success", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Output"), result_cap: None, line: 308 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 311, members: &[
        Member { name: "copy", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 313 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 316, members: &[
        Member { name: "at", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 319 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 322, members: &[
        Member { name: "atSet", recv: Some(Capability::Modify), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 325 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 328, members: &[
        Member { name: "size", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 330 },
        Member { name: "nth", recv: Some(Capability::Read), params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 331 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 334, members: &[
        Member { name: "length", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 335 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 338, members: &[
        Member { name: "eq", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 340 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 343, members: &[
        Member { name: "less", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 345 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 348, members: &[
    ] },
    Protocol { name: "Add", assoc: &["Other"], line: 350, members: &[
        Member { name: "add", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 352 },
    ] },
    Protocol { name: "Mul", assoc: &["Other"], line: 355, members: &[
        Member { name: "mul", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 357 },
    ] },
    Protocol { name: "FromString", assoc: &[], line: 360, members: &[
        Member { name: "fromString", recv: None, params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 361 },
    ] },
    Protocol { name: "Bytes", assoc: &[], line: 364, members: &[
        Member { name: "bytes", recv: Some(Capability::Read), params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 365 },
        Member { name: "byteLength", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 366 },
    ] },
];
