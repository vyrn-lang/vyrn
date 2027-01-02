//! A program that continues another in the same memory, as an entry of `vyrn repl` does.
//!
//! Each entry is a module of its own ([`crate::direct::compile_entry`]). It imports the
//! session's memory, puts its statics after the statics of every entry before it, and
//! finds each module state an earlier entry holds at the address that entry gave it
//! ([`vyrn_frontend::ast::Held`]). The heap begins at one address in every module, so a
//! heap value of an earlier entry is valid as it is.
//!
//! A function value names its code by a number. The high half of the number is the entry
//! whose module holds the code, so a call, a copy or a release of another entry's value
//! goes to the host ([`IMPORTS`]), which calls the export of that entry's module.

use vyrn_frontend::ast::Type;
use vyrn_frontend::hash::QuickMap;

/// The import module of an entry: `memory`, and `call(name, length, tag, at)`, which calls
/// the export `name` of the entry that `tag` names. Its arguments lie at `at`, one every
/// [`WORD`] bytes, and its results replace them.
pub const IMPORTS: &str = "vyrn_session";

/// The bytes one argument or result takes in [`IMPORTS`]'s `call`.
pub const WORD: u32 = 16;

/// Where the statics of the first entry begin.
pub const BASE: u32 = crate::wasm::DATA_BASE;

/// How far left the entry stands in a function value's number.
pub const OWNER: i64 = 32;

/// The entry a function value's number names.
pub fn owner(tag: i64) -> i64 {
    tag >> OWNER
}

/// What an entry's module is linked against.
#[derive(Debug, Clone, Default)]
pub struct Link {
    /// The entry's number, from 1.
    pub entry: i64,
    /// Where its statics begin, a multiple of 16.
    pub base: u32,
    /// The address of each module state an earlier entry holds, by linked name.
    pub held: QuickMap<String, u32>,
}

/// What an entry leaves for the next.
#[derive(Debug, Clone, Default)]
pub struct Left {
    /// The end of its statics.
    pub end: u32,
    /// Its module state: linked name, address and type.
    pub state: Vec<(String, u32, Type)>,
}
