// Written by prelude::tests::the_built_in_impls_are_fresh from std.
// Do not edit: the test fails when this file differs from a fresh run, and
// VYRN_PIN=write rewrites it.

use super::Part;
use crate::ast::Type;

#[rustfmt::skip]
pub static BUILT_IN: &[(&str, &str)] = &[("Add", "Float32"), ("Add", "Float64"), ("Add", "Int16"), ("Add", "Int32"), ("Add", "Int64"), ("Add", "Int8"), ("Add", "String"), ("Add", "UInt16"), ("Add", "UInt32"), ("Add", "UInt64"), ("Add", "UInt8"), ("Bytes", "String"), ("Copy", "Array"), ("Copy", "Map"), ("Copy", "String"), ("Eq", "Bool"), ("Eq", "Float32"), ("Eq", "Float64"), ("Eq", "Int16"), ("Eq", "Int32"), ("Eq", "Int64"), ("Eq", "Int8"), ("Eq", "String"), ("Eq", "UInt16"), ("Eq", "UInt32"), ("Eq", "UInt64"), ("Eq", "UInt8"), ("FromString", "String"), ("Hashable", "Int64"), ("Hashable", "String"), ("Index", "Array"), ("Index", "Map"), ("Index", "String"), ("IndexStore", "Array"), ("IndexStore", "Map"), ("Iterate", "Array"), ("Iterate", "Map"), ("Iterate", "String"), ("Length", "Array"), ("Length", "Map"), ("Mul", "Float32"), ("Mul", "Float64"), ("Mul", "Int16"), ("Mul", "Int32"), ("Mul", "Int64"), ("Mul", "Int8"), ("Mul", "UInt16"), ("Mul", "UInt32"), ("Mul", "UInt64"), ("Mul", "UInt8"), ("Num", "Float32"), ("Num", "Float64"), ("Num", "Int16"), ("Num", "Int32"), ("Num", "Int64"), ("Num", "Int8"), ("Num", "UInt16"), ("Num", "UInt32"), ("Num", "UInt64"), ("Num", "UInt8"), ("Ord", "Float32"), ("Ord", "Float64"), ("Ord", "Int16"), ("Ord", "Int32"), ("Ord", "Int64"), ("Ord", "Int8"), ("Ord", "String"), ("Ord", "UInt16"), ("Ord", "UInt32"), ("Ord", "UInt64"), ("Ord", "UInt8"), ("Show", "Bool"), ("Show", "Float32"), ("Show", "Float64"), ("Show", "Int16"), ("Show", "Int32"), ("Show", "Int64"), ("Show", "Int8"), ("Show", "String"), ("Show", "UInt16"), ("Show", "UInt32"), ("Show", "UInt64"), ("Show", "UInt8")];

#[rustfmt::skip]
pub static KEYED: &[(&str, &str, Part, Part)] = &[("Index", "Array", Part::Of(Type::Int), Part::Arg(0)), ("Index", "Map", Part::Arg(0), Part::OptionOf(1)), ("Index", "String", Part::Of(Type::Int), Part::Of(Type::IntN { bits: 8, signed: false })), ("IndexStore", "Array", Part::Of(Type::Int), Part::Arg(0)), ("IndexStore", "Map", Part::Arg(0), Part::Arg(1))];
