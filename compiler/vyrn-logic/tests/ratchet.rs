//! The logic holds nothing of Lean's: std/logic declares what every proof
//! reads, and the compiler's theorems are std's (decided 2026-12-17 by the
//! user).

use std::path::Path;

/// No Lean source and no export of Lean's own library is left beside the
/// images, each of a std module.
#[test]
fn the_logic_holds_no_lean() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("logic");
    let files = std::fs::read_dir(dir).expect("the logic directory");
    let lean: Vec<_> = (files.map(|f| f.expect("a directory entry").path()))
        .filter(|p| (p.extension()).is_some_and(|e| e == "lean" || e == "ndjson"))
        .collect();
    assert!(lean.is_empty(), "write it in Vyrn instead: {lean:?}");
}
