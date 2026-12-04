//! The run-time layout of each built-in type whose `intrinsic type`
//! declaration states its fields: the parts in declared order and the index
//! of each field. Written by prelude::tests::the_layouts_are_fresh from std.
//! Do not edit: the test fails when this file differs from a fresh run, and
//! VYRN_PIN=write rewrites it.

pub use super::LayoutPart;

/// `Array`.
pub mod array {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Ptr, LayoutPart::I64, LayoutPart::I64];
    pub const DATA: usize = 0;
    pub const LEN: usize = 1;
    pub const CAP: usize = 2;
}

/// `Map`.
pub mod map {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Ptr, LayoutPart::Ptr, LayoutPart::I64, LayoutPart::I64, LayoutPart::Ptr];
    pub const KEYS: usize = 0;
    pub const VALS: usize = 1;
    pub const LEN: usize = 2;
    pub const CAP: usize = 3;
    pub const IDX: usize = 4;
}

/// `SmallArray`.
pub mod small_array {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::I64, LayoutPart::I64, LayoutPart::Ptr, LayoutPart::Inline];
    pub const LEN: usize = 0;
    pub const CAP: usize = 1;
    pub const DATA: usize = 2;
    pub const INLINE: usize = 3;
}

/// `String`.
pub mod string {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::U32, LayoutPart::U32];
    pub const LEN: usize = 0;
    pub const CAP: usize = 1;
}

/// Each type by name, with its fields' names and parts in declared order.
pub const NAMED: &[(&str, &[&str], &[LayoutPart])] = &[
    ("Array", &["data", "len", "cap"], array::PARTS),
    ("Map", &["keys", "vals", "len", "cap", "idx"], map::PARTS),
    ("SmallArray", &["len", "cap", "data", "inline"], small_array::PARTS),
    ("String", &["len", "cap"], string::PARTS),
];
