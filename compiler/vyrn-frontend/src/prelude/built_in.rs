// Written by prelude::tests::the_built_in_impls_are_fresh from std.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

#[rustfmt::skip]
pub static BUILT_IN: &[(&str, &str)] = &[("Hashable", "Int64"), ("Hashable", "String"), ("Index", "Array"), ("Index", "Map"), ("Index", "String"), ("IndexStore", "Array"), ("IndexStore", "Map"), ("Iterate", "Array"), ("Iterate", "Map"), ("Iterate", "String"), ("Length", "Array"), ("Length", "Map"), ("Show", "Bool"), ("Show", "Float32"), ("Show", "Float64"), ("Show", "Int16"), ("Show", "Int32"), ("Show", "Int64"), ("Show", "Int8"), ("Show", "String"), ("Show", "UInt16"), ("Show", "UInt32"), ("Show", "UInt64"), ("Show", "UInt8")];
