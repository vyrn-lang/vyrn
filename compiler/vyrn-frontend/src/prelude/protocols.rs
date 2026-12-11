// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14123;

pub const COUNT: usize = 19;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 295, members: &[
        Member { name: "release", recv: Some(Capability::Consume), params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 296 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 299, members: &[
    ] },
    Protocol { name: "Scoped", assoc: &[], line: 301, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 303, members: &[
        Member { name: "toString", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 304 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 307, members: &[
        Member { name: "hash", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 308 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 311, members: &[
        Member { name: "isSuccess", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 313 },
        Member { name: "success", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Output"), result_cap: None, line: 314 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 317, members: &[
        Member { name: "copy", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 319 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 322, members: &[
        Member { name: "at", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 325 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 328, members: &[
        Member { name: "atSet", recv: Some(Capability::Modify), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 331 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 334, members: &[
        Member { name: "size", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 336 },
        Member { name: "nth", recv: Some(Capability::Read), params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 337 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 340, members: &[
        Member { name: "length", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 341 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 344, members: &[
        Member { name: "eq", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 346 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 349, members: &[
        Member { name: "less", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 351 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 354, members: &[
    ] },
    Protocol { name: "Add", assoc: &["Other"], line: 356, members: &[
        Member { name: "add", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 358 },
    ] },
    Protocol { name: "Mul", assoc: &["Other"], line: 361, members: &[
        Member { name: "mul", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 363 },
    ] },
    Protocol { name: "FromString", assoc: &[], line: 366, members: &[
        Member { name: "fromString", recv: None, params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 367 },
    ] },
    Protocol { name: "Bytes", assoc: &[], line: 370, members: &[
        Member { name: "bytes", recv: Some(Capability::Read), params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 371 },
        Member { name: "byteLength", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 372 },
    ] },
    Protocol { name: "FromNat", assoc: &[], line: 375, members: &[
        Member { name: "fromNat", recv: None, params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 376 },
    ] },
];
