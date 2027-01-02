//! The run-time layout of each built-in type whose `intrinsic type`
//! declaration states its fields: the parts in declared order and the index
//! of each field. Written by prelude::tests::the_layouts_are_fresh from std.
//! Do not edit: the test fails when this file differs from a fresh run, and
//! VYRN_PIN=write rewrites it.

pub use super::LayoutPart;
pub use crate::layout::Leaf;

/// `Array`.
pub mod array {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I64)];
    pub const LEN: usize = 0;
    pub const CAP: usize = 1;
}

/// `Audit`.
pub mod audit {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I32), LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr];
    pub const LIVE: usize = 0;
    pub const BYTES: usize = 1;
    pub const PRE: usize = 2;
    pub const MID: usize = 3;
    pub const POST: usize = 4;
    pub const TWICE: usize = 5;
    pub const TABLE: usize = 6;
}

/// `BoundedArray`.
pub mod bounded_array {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::One(Leaf::I64), LayoutPart::Inline];
    pub const LEN: usize = 0;
    pub const INLINE: usize = 1;
}

/// `Chunk`.
pub mod chunk {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr];
    pub const OLDER: usize = 0;
    pub const END: usize = 1;
    pub const NEXT: usize = 2;
    pub const SPARE: usize = 3;
}

/// `Heap`.
pub mod heap {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addrs(113), LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr, LayoutPart::One(Leaf::I32), LayoutPart::Many(Leaf::I8, 4096), LayoutPart::One(Leaf::I32), LayoutPart::Many(Leaf::I8, 4096), LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I8), LayoutPart::One(Leaf::I8), LayoutPart::Many(Leaf::I64, 4), LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I32), LayoutPart::Many(Leaf::I8, 28), LayoutPart::Many(Leaf::I64, 0)];
    pub const AUDIT: usize = 0;
    pub const ENV: usize = 1;
    pub const ENVS: usize = 2;
    pub const HEADS: usize = 3;
    pub const TOP: usize = 4;
    pub const CHUNK: usize = 5;
    pub const NEXT: usize = 6;
    pub const ROUTED: usize = 7;
    pub const OUT: usize = 8;
    pub const OUT_LEN: usize = 9;
    pub const INPUT: usize = 10;
    pub const IN_LEN: usize = 11;
    pub const IN_POS: usize = 12;
    pub const SLURPED: usize = 13;
    pub const MOVED: usize = 14;
    pub const NEWLINE: usize = 15;
    pub const EXITING: usize = 16;
    pub const SCRATCH: usize = 17;
    pub const TICKS: usize = 18;
    pub const SECRET: usize = 19;
    pub const FACTOR: usize = 20;
    pub const MEMORY: usize = 21;
    pub const DIGITS: usize = 22;
    pub const BLOCKS: usize = 23;
}

/// `Image`.
pub mod image {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::One(Leaf::I32), LayoutPart::Many(Leaf::I64, 2)];
    pub const SAVED: usize = 0;
    pub const ROOT: usize = 1;
    pub const TURNS: usize = 2;
    pub const SECRET: usize = 3;
}

/// `Map`.
pub mod map {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I32), LayoutPart::Addr, LayoutPart::One(Leaf::I32)];
    pub const KEYS: usize = 0;
    pub const VALS: usize = 1;
    pub const LEN: usize = 2;
    pub const CAP: usize = 3;
    pub const IDX: usize = 4;
    pub const USED: usize = 5;
}

/// `Region`.
pub mod region {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Many(Leaf::I64, 2), LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I64), LayoutPart::One(Leaf::I32), LayoutPart::One(Leaf::I32), LayoutPart::Addr, LayoutPart::Addr, LayoutPart::One(Leaf::I32), LayoutPart::Addr];
    pub const OUTER: usize = 0;
    pub const OF: usize = 1;
    pub const ASK: usize = 2;
    pub const ROOM: usize = 3;
    pub const HIGH: usize = 4;
    pub const BLOCKS: usize = 5;
    pub const OPEN: usize = 6;
    pub const UNITS: usize = 7;
    pub const BLOCK: usize = 8;
    pub const OR_ELSE: usize = 9;
    pub const END: usize = 10;
}

/// `Sizes`.
pub mod sizes {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr];
    pub const COUNT: usize = 0;
    pub const BYTES: usize = 1;
}

/// `Transfer`.
pub mod transfer {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr, LayoutPart::Addr];
    pub const AT: usize = 0;
    pub const LEN: usize = 1;
    pub const DONE: usize = 2;
}

/// `Unit`.
pub mod unit {
    use super::{LayoutPart, Leaf};
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::One(Leaf::I32)];
    pub const OF: usize = 0;
    pub const COUNT: usize = 1;
}

/// `Wording`.
pub mod wording {
    use super::LayoutPart;
    pub const PARTS: &[LayoutPart] = &[LayoutPart::Addr, LayoutPart::Addr];
    pub const BEFORE: usize = 0;
    pub const AFTER: usize = 1;
}

/// Each type by name, with its fields' names and parts in declared order.
pub const NAMED: &[(&str, &[&str], &[LayoutPart])] = &[
    ("Array", &["len", "cap"], array::PARTS),
    ("Audit", &["live", "bytes", "pre", "mid", "post", "twice", "table"], audit::PARTS),
    ("BoundedArray", &["len", "inline"], bounded_array::PARTS),
    ("Chunk", &["older", "end", "next", "spare"], chunk::PARTS),
    ("Heap", &["audit", "env", "envs", "heads", "top", "chunk", "next", "routed", "out", "outLen", "input", "inLen", "inPos", "slurped", "moved", "newline", "exiting", "scratch", "ticks", "secret", "factor", "memory", "digits", "blocks"], heap::PARTS),
    ("Image", &["saved", "root", "turns", "secret"], image::PARTS),
    ("Map", &["keys", "vals", "len", "cap", "idx", "used"], map::PARTS),
    ("Region", &["outer", "of", "ask", "room", "high", "blocks", "open", "units", "block", "orElse", "end"], region::PARTS),
    ("Sizes", &["count", "bytes"], sizes::PARTS),
    ("Transfer", &["at", "len", "done"], transfer::PARTS),
    ("Unit", &["of", "count"], unit::PARTS),
    ("Wording", &["before", "after"], wording::PARTS),
];

/// Each field that holds the address of a column, `vals: Addr<V>`: the type, the
/// field, and which type argument the column's elements have.
pub const COLUMNS: &[(&str, &str, usize)] = &[
    ("Map", "vals", 1),
];
