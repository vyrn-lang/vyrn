// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 14193;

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
    Protocol { name: "Fallible", assoc: &["Output", "Failure"], line: 312, members: &[
        Member { name: "isSuccess", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 315 },
        Member { name: "success", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Output"), result_cap: None, line: 316 },
        Member { name: "failure", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Failure"), result_cap: None, line: 317 },
        Member { name: "fail", recv: None, params: &[(Ty::Param("Failure"), Capability::Consume)], ret: Ty::Implementer, result_cap: None, line: 318 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 321, members: &[
        Member { name: "copy", recv: Some(Capability::Read), params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 323 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 326, members: &[
        Member { name: "at", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 329 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 332, members: &[
        Member { name: "atSet", recv: Some(Capability::Modify), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 335 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 338, members: &[
        Member { name: "size", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 340 },
        Member { name: "nth", recv: Some(Capability::Read), params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 341 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 344, members: &[
        Member { name: "length", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 345 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 348, members: &[
        Member { name: "eq", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 350 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 353, members: &[
        Member { name: "less", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 355 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 358, members: &[
    ] },
    Protocol { name: "Add", assoc: &["Other"], line: 360, members: &[
        Member { name: "add", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 362 },
    ] },
    Protocol { name: "Mul", assoc: &["Other"], line: 365, members: &[
        Member { name: "mul", recv: Some(Capability::Read), params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Param("Other"), result_cap: None, line: 367 },
    ] },
    Protocol { name: "FromString", assoc: &[], line: 370, members: &[
        Member { name: "fromString", recv: None, params: &[(Ty::Of(Type::Str), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 371 },
    ] },
    Protocol { name: "Bytes", assoc: &[], line: 374, members: &[
        Member { name: "bytes", recv: Some(Capability::Read), params: &[], ret: Ty::Array(Type::IntN { bits: 8, signed: false }), result_cap: None, line: 375 },
        Member { name: "byteLength", recv: Some(Capability::Read), params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 376 },
    ] },
    Protocol { name: "FromNat", assoc: &[], line: 379, members: &[
        Member { name: "fromNat", recv: None, params: &[(Ty::Named("Nat"), Capability::Read)], ret: Ty::Implementer, result_cap: None, line: 380 },
    ] },
    Protocol { name: "Contains", assoc: &["Key"], line: 383, members: &[
        Member { name: "has", recv: Some(Capability::Read), params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 385 },
    ] },
];
