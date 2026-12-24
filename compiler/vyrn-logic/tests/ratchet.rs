//! The Lean in the logic only shrinks: std/logic and the compiler's
//! theorems move into Vyrn source, and each move deletes its Lean
//! (decided 2026-12-17 by the user). A count that drops is written down
//! here, so it can never grow back.

use std::io::BufReader;
use std::path::PathBuf;
use vyrn_logic::{export, Env};

/// The constants of Lean's own library that `base.ndjson` holds.
const INIT_CONSTANTS: usize = 95;

fn logic_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("logic")
}

/// Holds `now` to `pin`: growth fails, and so does a drop not written down.
fn ratchet(what: &str, now: usize, pin: usize) {
    assert!(
        now <= pin,
        "{what} grew from {pin} to {now}: port it to Vyrn instead"
    );
    assert!(
        now == pin,
        "{what} dropped from {pin} to {now}: lower the pin in tests/ratchet.rs"
    );
}

/// The proofs are Vyrn's: no Lean source is left beside the exports.
#[test]
fn the_logic_holds_no_lean() {
    let files = std::fs::read_dir(logic_dir()).expect("the logic directory");
    let lean: Vec<_> = (files.map(|f| f.expect("a directory entry").path()))
        .filter(|p| p.extension().is_some_and(|e| e == "lean"))
        .collect();
    assert!(lean.is_empty(), "write it in Vyrn instead: {lean:?}");
}

#[test]
fn the_init_constants_never_grow() {
    let mut env = Env::default();
    let input = std::fs::File::open(logic_dir().join("base.ndjson")).expect("the export file");
    export::admit(&mut env, BufReader::new(input)).expect("a well-formed export");
    ratchet(
        "Lean's Init constants in the export",
        env.consts().len(),
        INIT_CONSTANTS,
    );
}
