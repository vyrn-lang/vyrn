// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13801;

pub const COUNT: usize = 13;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 290, members: &[
        Member { name: "release", recv: Capability::Consume, params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 291 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 294, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 296, members: &[
        Member { name: "toString", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 297 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 300, members: &[
        Member { name: "hash", recv: Capability::Read, params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 301 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 304, members: &[
        Member { name: "isSuccess", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 306 },
        Member { name: "success", recv: Capability::Read, params: &[], ret: Ty::Param("Output"), result_cap: None, line: 307 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 310, members: &[
        Member { name: "copy", recv: Capability::Read, params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 312 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 315, members: &[
        Member { name: "at", recv: Capability::Read, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 318 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 321, members: &[
        Member { name: "atSet", recv: Capability::Modify, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 324 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 327, members: &[
        Member { name: "size", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 329 },
        Member { name: "nth", recv: Capability::Read, params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 330 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 333, members: &[
        Member { name: "length", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 334 },
    ] },
    Protocol { name: "Eq", assoc: &["Other"], line: 337, members: &[
        Member { name: "eq", recv: Capability::Read, params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 339 },
    ] },
    Protocol { name: "Ord", assoc: &["Other"], line: 342, members: &[
        Member { name: "less", recv: Capability::Read, params: &[(Ty::Param("Other"), Capability::Read)], ret: Ty::Of(Type::Bool), result_cap: None, line: 344 },
    ] },
    Protocol { name: "Num", assoc: &[], line: 347, members: &[
    ] },
];
