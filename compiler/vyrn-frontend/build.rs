//! Writes the std export index of the types the compiler supplies: each
//! `export intrinsic type` line of a top-level `std/*.vyrn` module, as
//! `(type key, module spec)` rows sorted by key (`prelude::TYPE_HOMES`).
//! Read at build time, because a load that read the index from its std root
//! would read every std module on each mention of a home.
//!
//! Only the declaring modules rerun it, so an edit to any other std module
//! rebuilds no compiler. A declaration added elsewhere fails
//! `prelude::tests::the_type_homes_are_fresh` until this script reruns.

use std::path::Path;

fn main() {
    let std_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std");
    println!("cargo:rerun-if-changed=build.rs");
    let mut rows = Vec::new();
    for entry in std::fs::read_dir(&std_dir).expect("the std tree beside the compiler") {
        let path = entry.expect("a std entry").path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str()?.strip_suffix(".vyrn"))
        else {
            continue;
        };
        let text = std::fs::read_to_string(&path).expect("a std module reads");
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("export intrinsic type ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                rows.push(format!("    (\"{name}\", \"std/{stem}\"),\n"));
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    rows.sort();
    let out =
        Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("type_homes.rs");
    std::fs::write(out, format!("&[\n{}]\n", rows.concat())).expect("OUT_DIR is writable");
}
