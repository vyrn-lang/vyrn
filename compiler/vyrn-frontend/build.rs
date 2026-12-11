//! Writes the std export index of the types the compiler supplies: each
//! `export intrinsic type` line of a top-level `std/*.vyrn` module, as
//! `(type key, module spec)` rows sorted by key (`prelude::TYPE_HOMES`), and
//! each function of an `impl T { .. }` of such a module as `(type key, name)`
//! rows (`prelude::TYPE_HOME_FNS`), and the text of each such module that
//! declares an `intrinsic fn` in such a block (`prelude::methods`). A block's
//! head line starts with `impl`, its type is the one after ` for ` where it
//! names a protocol, each function's line starts `    fn ` or
//! `    intrinsic fn `, and its `}` stands alone on a line. A protocol's
//! member is a home function of `std/arrays` alone: `xs.map(f)` links it,
//! and it holds the impls of every container a literal builds. Another
//! home's protocol member (`Stream`'s `map`) is a row of
//! `prelude::TYPE_HOME_BUILT_FNS`: it links its home only in a program that
//! also calls a builtin building the type (`fromArray`), so no other `.map`
//! program carries that module's state.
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
    let mut built = Vec::new();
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
        let mut homes = Vec::new();
        let mut own = Vec::new();
        let mut intrinsic = false;
        // The block's type, and whether it implements a protocol.
        let mut block: Option<(String, bool)> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("export intrinsic type ") {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                rows.push(format!("    (\"{name}\", \"std/{stem}\"),\n"));
                println!("cargo:rerun-if-changed={}", path.display());
                homes.push(name);
            } else if line.starts_with("impl") {
                let head = line["impl".len()..].trim_start();
                let protocol = head.contains(" for ");
                let head = match (head.split_once(" for "), head.strip_prefix('<')) {
                    (Some((_, t)), _) => t,
                    (None, Some(rest)) => rest.split_once('>').map_or("", |(_, t)| t.trim_start()),
                    (None, None) => head,
                };
                let ty = head.chars().take_while(|c| c.is_ascii_alphanumeric());
                block = Some((ty.collect(), protocol));
            } else if line == "}" {
                block = None;
            } else if block.is_some() && line.starts_with("    intrinsic fn ") {
                intrinsic = true;
            } else if let (Some((ty, protocol)), Some(rest)) =
                (&block, line.strip_prefix("    fn "))
            {
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                // A protocol member without `self` (`wrap`) is reached as
                // `Array.wrap` alone, which the head links.
                let params = rest.split_once('(').map_or("", |(_, p)| p);
                if *protocol && !params.split(')').next().unwrap_or("").contains("self") {
                    continue;
                }
                own.push((ty.clone(), *protocol, name));
            }
        }
        if !homes.is_empty() {
            // A protocol member that `std/arrays` writes for a type of
            // another home links no other module. Another home's protocol
            // member links it only where a builtin builds its type.
            for (ty, protocol, name) in own {
                let row = format!("    (\"{ty}\", \"{name}\"),\n");
                match (protocol, homes.contains(&ty)) {
                    (false, _) => fns.push(row),
                    (true, true) if stem == "arrays" => fns.push(row),
                    (true, true) => built.push(row),
                    (true, false) => {}
                }
            }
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
    built.sort();
    write("type_home_built_fns.rs", &built);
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
