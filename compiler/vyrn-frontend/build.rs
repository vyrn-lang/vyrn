//! Writes the std export index of the types the compiler supplies: each
//! `export intrinsic type` line of a top-level `std/*.vyrn` module, as
//! `(type key, module spec)` rows sorted by key (`prelude::TYPE_HOMES`), and
//! each function of an `impl T { .. }` of such a module as `(type key, name)`
//! rows (`prelude::TYPE_HOME_FNS`), and the text of each such module that
//! declares an `intrinsic fn` in such a block (`prelude::methods`). A
//! module is also the home of a type it declares `export type` and writes a
//! constructor protocol's impl for (`impl Mappable for Option<_>`) or an
//! inherent impl for (`impl String { .. }`). A
//! block's head line starts with `impl`, its type is the one after ` for `
//! where it names a protocol, each function's line starts `    fn ` or
//! `    intrinsic fn `, and its `}` stands alone on a line. A home's protocol
//! member is a row of `prelude::TYPE_HOME_FNS`: `xs.map(f)` links every home
//! that implements `map`. In a home with module state (a top-level `let`)
//! it is a row of `prelude::TYPE_HOME_BUILT_FNS` instead: it links its home
//! only in a program that also calls a builtin building the type
//! (`fromArray`), so no other `.map` program carries that state.
//! An intrinsic is no home function: no program links it.
//! Each module `<stem>.page.vyrn` is a row `"<stem>"` (`loader::PAGE_MODULES`).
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
    // The homes' types that `export type` declares (`prelude::TYPE_HOME_NAMED`).
    let mut named = Vec::new();
    let mut sources = Vec::new();
    let mut pages = Vec::new();
    for entry in std::fs::read_dir(&std_dir).expect("the std tree beside the compiler") {
        let path = entry.expect("a std entry").path();
        let Some(stem) = path
            .file_name()
            .and_then(|n| n.to_str()?.strip_suffix(".vyrn"))
        else {
            continue;
        };
        if let Some(stem) = stem.strip_suffix(".page") {
            println!("cargo:rerun-if-changed={}", path.display());
            pages.push(format!("    \"{stem}\",\n"));
        }
        let text = std::fs::read_to_string(&path).expect("a std module reads");
        let mut homes = Vec::new();
        // Each type the module declares `export type`, and each it writes a
        // constructor protocol's impl (`impl P for T<_>`) or an inherent impl for.
        let (mut declared, mut ctor) = (Vec::new(), Vec::new());
        // Whether the module holds module state.
        let mut stateful = false;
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
                homes.push(name);
            } else if let Some(rest) = line.strip_prefix("export type ") {
                declared.push(
                    rest.chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect(),
                );
            } else if line.starts_with("let ") {
                stateful = true;
            } else if line.starts_with("impl") {
                let head = line["impl".len()..].trim_start();
                let protocol = head.contains(" for ");
                let head = match (head.split_once(" for "), head.strip_prefix('<')) {
                    (Some((_, t)), _) => t,
                    (None, Some(rest)) => rest.split_once('>').map_or("", |(_, t)| t.trim_start()),
                    (None, None) => head,
                };
                let ty: String = head
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                let args = head[ty.len()..].split('{').next().unwrap_or("");
                if !protocol || args.contains('_') {
                    ctor.push(ty.clone());
                }
                block = Some((ty, protocol));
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
        // A module is also the home of a type it declares and writes a
        // constructor protocol's impl or an inherent impl for (`Option` in
        // `std/option`, `String` in `std/strings`).
        for name in declared.into_iter().filter(|t| ctor.contains(t)) {
            rows.push(format!("    (\"{name}\", \"std/{stem}\"),\n"));
            named.push(format!("    \"{name}\",\n"));
            homes.push(name);
        }
        if !homes.is_empty() {
            println!("cargo:rerun-if-changed={}", path.display());
            // A dot call that spells a home's protocol member links the
            // home, but a home with module state only where a builtin builds
            // its type, so no other `.map` program carries that state.
            for (ty, protocol, name) in own {
                let row = format!("    (\"{ty}\", \"{name}\"),\n");
                match (protocol, homes.contains(&ty)) {
                    (false, _) => fns.push(row),
                    (true, true) if !stateful => fns.push(row),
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
    pages.sort();
    write("page_modules.rs", &pages);
    write("type_homes.rs", &rows);
    write("type_home_fns.rs", &fns);
    built.sort();
    write("type_home_built_fns.rs", &built);
    named.sort();
    write("type_home_named.rs", &named);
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
