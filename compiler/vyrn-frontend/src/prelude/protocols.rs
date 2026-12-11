// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13991;

pub const COUNT: usize = 14;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 293, members: &[
        Member { name: "release", recv: Capability::Consume, params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 294 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 297, members: &[
    ] },
    Protocol { name: "Scoped", assoc: &[], line: 299, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 301, members: &[
        Member { name: "toString", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 302 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 305, members: &[
        Member { name: "hash", recv: Capability::Read, params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 306 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 309, members: &[
        Member { name: "isSuccess", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 311 },
        Member { name: "success", recv: Capability::Read, params: &[], ret: Ty::Param("Output"), result_cap: None, line: 312 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 315, members: &[
        Member { name: "copy", recv: Capability::Read, params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 317 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 320, members: &[
        Member { name: "at", recv: Capability::Read, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 323 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 326, members: &[
        Member { name: "atSet", recv: Capability::Modify, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 329 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 332, members: &[
        Member { name: "size", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 334 },
        Member { name: "nth", recv: Capability::Read, params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 335 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 338, members: &[
        Member { name: "length", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 339 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 342, members: &[
        Member { name: "eq", recv: Capability::Read, params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 344 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 347, members: &[
        Member { name: "less", recv: Capability::Read, params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 349 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 352, members: &[
    ] },
];
