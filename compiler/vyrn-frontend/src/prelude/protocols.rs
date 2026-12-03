// Written by prelude::tests::the_protocol_table_is_fresh from prelude.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::{Member, Protocol, Ty};
use crate::ast::{Capability, Type};

/// The byte offset of the prelude's first protocol: a compile parses the text
/// before it.
#[rustfmt::skip]
pub const SECTION: usize = 13718;

pub const COUNT: usize = 10;

#[rustfmt::skip]
pub static PROTOCOLS: [Protocol; COUNT] = [
    Protocol { name: "Owned", assoc: &[], line: 289, members: &[
        Member { name: "release", recv: Capability::Consume, params: &[], ret: Ty::Of(Type::Unit), result_cap: None, line: 290 },
    ] },
    Protocol { name: "MustUse", assoc: &[], line: 293, members: &[
    ] },
    Protocol { name: "Show", assoc: &[], line: 295, members: &[
        Member { name: "show", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Str), result_cap: None, line: 296 },
    ] },
    Protocol { name: "Hashable", assoc: &[], line: 299, members: &[
        Member { name: "hash", recv: Capability::Read, params: &[], ret: Ty::Of(Type::IntN { bits: 64, signed: false }), result_cap: None, line: 300 },
    ] },
    Protocol { name: "Fallible", assoc: &["Output"], line: 303, members: &[
        Member { name: "isSuccess", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Bool), result_cap: None, line: 305 },
        Member { name: "success", recv: Capability::Read, params: &[], ret: Ty::Param("Output"), result_cap: None, line: 306 },
    ] },
    Protocol { name: "Copy", assoc: &["Copied"], line: 309, members: &[
        Member { name: "copy", recv: Capability::Read, params: &[], ret: Ty::Param("Copied"), result_cap: None, line: 311 },
    ] },
    Protocol { name: "Index", assoc: &["Key", "Item"], line: 314, members: &[
        Member { name: "at", recv: Capability::Read, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 317 },
    ] },
    Protocol { name: "IndexStore", assoc: &["Key", "Item"], line: 320, members: &[
        Member { name: "atSet", recv: Capability::Modify, params: &[(Ty::Param("Key"), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Modify), line: 323 },
    ] },
    Protocol { name: "Iterate", assoc: &["Item"], line: 326, members: &[
        Member { name: "size", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 328 },
        Member { name: "nth", recv: Capability::Read, params: &[(Ty::Of(Type::Int), Capability::Read)], ret: Ty::Param("Item"), result_cap: Some(Capability::Read), line: 329 },
    ] },
    Protocol { name: "Length", assoc: &[], line: 332, members: &[
        Member { name: "length", recv: Capability::Read, params: &[], ret: Ty::Of(Type::Int), result_cap: None, line: 333 },
    ] },
];
