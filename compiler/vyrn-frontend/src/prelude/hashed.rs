// Written by prelude::tests::the_hashed_keys_are_fresh from std/hash.vyrn.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use crate::ast::Type;

#[rustfmt::skip]
pub static HASHED: &[Type] = &[Type::Int, Type::Str];
