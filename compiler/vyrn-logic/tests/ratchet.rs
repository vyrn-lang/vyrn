//! The Lean in the logic only shrinks: std/logic and the compiler's
//! theorems move into Vyrn source, and each move deletes its Lean
//! (decided 2026-12-17 by the user). A count that drops is written down
//! here, so it can never grow back.

use std::collections::BTreeSet;
use std::io::BufReader;
use std::path::PathBuf;
use vyrn_logic::{export, Env};

/// The lines of `logic/Logic.lean`.
const LOGIC_LEAN_LINES: usize = 5112;

/// The constants of Lean's own library that the exports reach together:
/// each one not declared by `Logic.lean`.
const INIT_CONSTANTS: usize = 2759;

const EXPORTS: [&str; 5] = [
    "logic.ndjson",
    "cert.ndjson",
    "prove.ndjson",
    "seq.ndjson",
    "toy.ndjson",
];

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

#[test]
fn logic_lean_never_grows() {
    let text = std::fs::read_to_string(logic_dir().join("Logic.lean")).expect("Logic.lean");
    ratchet("Logic.lean", text.lines().count(), LOGIC_LEAN_LINES);
}

#[test]
fn the_init_constants_never_grow() {
    let mut init = BTreeSet::new();
    for file in EXPORTS {
        let mut env = Env::default();
        let input = std::fs::File::open(logic_dir().join(file)).expect("the export file");
        export::admit(&mut env, BufReader::new(input)).expect("a well-formed export");
        for c in env.consts() {
            let name = env.store.show_name(c.name);
            let own = ["Vyrn.", "std.logic.", "_private.Logic."]
                .iter()
                .any(|p| name.starts_with(p));
            if !own {
                init.insert(name);
            }
        }
    }
    ratchet(
        "Lean's Init constants in the exports",
        init.len(),
        INIT_CONSTANTS,
    );
}
