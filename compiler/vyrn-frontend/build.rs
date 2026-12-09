//! Writes the std export index of the types the compiler supplies: each
//! `export intrinsic type` line of a top-level `std/*.vyrn` module, as
//! `(type key, module spec)` rows sorted by key (`prelude::TYPE_HOMES`), and
//! each function of an `impl T { .. }` of such a module as `(type key, name)`
//! rows (`prelude::TYPE_HOME_FNS`), and the text of each such module that
//! declares an `intrinsic fn` in such a block (`prelude::methods`). A block's
//! head line starts with `impl` and holds no ` for `, each function's line
//! starts `    fn ` or `    intrinsic fn `, and its `}` stands alone on a line.
//! An intrinsic is no home function: no program links it.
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
    let mut fns = Vec::new();
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(&std_dir).expect("the std tree beside the compiler") {
        let path = entry.expect("a std entry").path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str()?.strip_suffix(".vyrn"))
        else {
            continue;
        };
        let text = std::fs::read_to_string(&path).expect("a std module reads");
        let mut home = false;
        let mut own = Vec::new();
        let mut intrinsic = false;
        let mut block: Option<String> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("export intrinsic type ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                rows.push(format!("    (\"{name}\", \"std/{stem}\"),\n"));
                println!("cargo:rerun-if-changed={}", path.display());
                home = true;
            } else if line.starts_with("impl") && !line.contains(" for ") {
                let head = line["impl".len()..].trim_start();
                let head = match head.strip_prefix('<') {
                    Some(rest) => rest.split_once('>').map_or("", |(_, t)| t.trim_start()),
                    None => head,
                };
                let ty = head.chars().take_while(|c| c.is_ascii_alphanumeric());
                block = Some(ty.collect());
            } else if line == "}" {
                block = None;
            } else if block.is_some() && line.starts_with("    intrinsic fn ") {
                intrinsic = true;
            } else if let (Some(ty), Some(rest)) = (&block, line.strip_prefix("    fn ")) {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                own.push(format!("    (\"{ty}\", \"{name}\"),\n"));
            }
        }
        if home {
            fns.append(&mut own);
            if intrinsic {
                sources.push(path.display().to_string());
            }
        }
    }
    rows.sort();
    fns.sort();
    let dir = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let write = |file: &str, rows: &[String]| {
        let out = Path::new(&dir).join(file);
        std::fs::write(out, format!("&[\n{}]\n", rows.concat())).expect("OUT_DIR is writable");
    };
    write("type_homes.rs", &rows);
    write("type_home_fns.rs", &fns);
    sources.sort();
    let sources: Vec<String> = (sources.iter())
        .map(|path| {
            format!(
                "    include_str!(r\"{path}\"),
"
            )
        })
        .collect();
    write("method_sources.rs", &sources);
}
