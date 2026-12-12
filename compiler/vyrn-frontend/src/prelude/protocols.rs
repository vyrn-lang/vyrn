// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14202;

pub const COUNT: usize = 20;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 296, members: &[
        Member { name: "release", recv: Some(Capability::Consume), params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 297 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 300, members: &[
    ] },
    Protocol { name: "Scoped", assoc: &[], line: 302, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 304, members: &[
        Member { name: "toString", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 305 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 308, members: &[
        Member { name: "hash", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 309 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 312, members: &[
        Member { name: "isSuccess", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 314 },
        Member { name: "success", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Output"), result_cap: None, line: 315 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 318, members: &[
        Member { name: "copy", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 320 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 323, members: &[
        Member { name: "at", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 326 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 329, members: &[
        Member { name: "atSet", recv: Some(Capability::Modify), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 332 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 335, members: &[
        Member { name: "size", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 337 },
        Member { name: "nth", recv: Some(Capability::Read), params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 338 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 341, members: &[
        Member { name: "length", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 342 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 345, members: &[
        Member { name: "eq", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 347 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 350, members: &[
        Member { name: "less", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 352 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 355, members: &[
    ] },
    Protocol { name: "Add", assoc: &["Other"], line: 357, members: &[
        Member { name: "add", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 359 },
    ] },
    Protocol { name: "Mul", assoc: &["Other"], line: 362, members: &[
        Member { name: "mul", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 364 },
    ] },
    Protocol { name: "FromString", assoc: &[], line: 367, members: &[
        Member { name: "fromString", recv: None, params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 368 },
    ] },
    Protocol { name: "Bytes", assoc: &[], line: 371, members: &[
        Member { name: "bytes", recv: Some(Capability::Read), params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 372 },
        Member { name: "byteLength", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 373 },
    ] },
    Protocol { name: "FromNat", assoc: &[], line: 376, members: &[
        Member { name: "fromNat", recv: None, params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 377 },
    ] },
    Protocol { name: "Contains", assoc: &["Key"], line: 380, members: &[
        Member { name: "has", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 382 },
    ] },
];
