//! The census of what the compiler knows about std by name, and of the std
//! functions no Vyrn body states.
//!
//! A Rust string literal outside a `#[cfg(test)]` module names std when its text
//! is a name some `std/*.vyrn` module exports (after an `@` and up to a route's
//! last `$`: `"@push"`, `"runtime$readFileV"`) or when it holds a `std/` path.
//! `tests/pins/std-names.tsv` counts those literals per crate, except the names
//! of the two built-in sums and their variants, which `tests/pins/sum-names.tsv`
//! counts one column per name, and of the prelude's protocols, which
//! `tests/pins/protocol-names.tsv` counts the same way. A postulate is a
//! function with no Vyrn body: a prelude row, an `intrinsic fn`, an `extern fn`,
//! or a std body that is empty or starts with the `noBody()` stub. A clause on
//! an `intrinsic fn`, an `extern fn` or a prelude protocol member is a
//! postulated clause: no body proves it.
//! `tests/pins/postulates.tsv` counts them per kind.
//!
//! Both pins only shrink: `VYRN_PIN=write` rewrites a pin whose counts fell and
//! refuses one whose counts grew. Grow a pin by hand, with a reason.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const CRATES: &[&str] = &[
    "vyrn-cli",
    "vyrn-codegen",
    "vyrn-frontend",
    "vyrn-genwasm",
    "vyrn-lower",
    "vyrn-lsp",
    "vyrn-play",
    "vyrn-syntax",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn files_with(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files_with(&p, ext, out);
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p)
        .unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
        .replace("\r\n", "\n")
}

/// The names the `std/*.vyrn` modules export: every `export` line's declared
/// name, after `to "..."`, `gen`, `extern`, `mut` and the declaration's keyword,
/// but an `intrinsic type`'s.
fn std_exports() -> BTreeSet<String> {
    let mut files = Vec::new();
    files_with(&repo_root().join("std"), "vyrn", &mut files);
    let mut names = BTreeSet::new();
    for f in files {
        for line in read(&f).lines() {
            let Some(rest) = line.strip_prefix("export ") else {
                continue;
            };
            let mut rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix("to ") {
                // `to "a", "b"`: skip every quoted specifier.
                let mut r = r.trim_start();
                while let Some(q) = r.strip_prefix('"') {
                    let end = q.find('"').expect("a closed specifier");
                    r = q[end + 1..].trim_start();
                    r = r.strip_prefix(',').unwrap_or(r).trim_start();
                }
                rest = r;
            }
            // A type the compiler supplies keeps its spelling in the compiler.
            if rest.starts_with("intrinsic type ") {
                continue;
            }
            let mut words = rest
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|w| !w.is_empty())
                .skip_while(|w| matches!(*w, "gen" | "extern" | "mut" | "intrinsic"));
            if let (Some("fn" | "type" | "protocol" | "contract"), Some(name)) =
                (words.next(), words.next())
            {
                names.insert(name.to_string());
            }
        }
    }
    names
}

/// The string literals of a Rust source outside `#[cfg(test)] mod` blocks, as
/// written between their quotes.
fn literals(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    // `#[cfg(test)]` seen; the next `{` at depth `skip_at` opens a skipped block.
    let mut test_attr = false;
    let mut depth = 0usize;
    let mut skip: Option<usize> = None;
    while i < b.len() {
        let c = b[i];
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b[i..].starts_with(b"/*") {
            let mut nest = 0usize;
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    nest += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    nest -= 1;
                    i += 2;
                    if nest == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if b[i..].starts_with(b"#[cfg(test)]") {
            test_attr = true;
            i += "#[cfg(test)]".len();
            continue;
        }
        let ident_before = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        // A raw string: `r"..."`, `r#"..."#`, `br"..."`.
        if !ident_before && (c == b'r' || (c == b'b' && b.get(i + 1) == Some(&b'r'))) {
            let mut j = i + if c == b'b' { 2 } else { 1 };
            let mut hashes = 0;
            while b.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) == Some(&b'"') {
                let close: Vec<u8> = std::iter::once(b'"')
                    .chain(std::iter::repeat_n(b'#', hashes))
                    .collect();
                let start = j + 1;
                let end = start
                    + src[start..]
                        .find(std::str::from_utf8(&close).expect("ascii"))
                        .expect("a closed raw string");
                if skip.is_none() {
                    out.push(src[start..end].to_string());
                }
                i = end + close.len();
                continue;
            }
        }
        if c == b'"' {
            let start = i + 1;
            let mut j = start;
            while b[j] != b'"' {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            if skip.is_none() {
                out.push(src[start..j].to_string());
            }
            i = j + 1;
            continue;
        }
        if c == b'\'' {
            // A char literal `'x'` or `'\n'`; anything else is a lifetime.
            if b.get(i + 1) == Some(&b'\\') {
                let mut j = i + 2;
                while b[j] != b'\'' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            let ch = src[i + 1..].chars().next().map_or(1, char::len_utf8);
            if b.get(i + 1 + ch) == Some(&b'\'') {
                i += ch + 2;
                continue;
            }
        }
        match c {
            b'{' => {
                if test_attr && skip.is_none() {
                    skip = Some(depth);
                }
                test_attr = false;
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if skip == Some(depth) {
                    skip = None;
                }
            }
            // `#[cfg(test)] fn ..;` or `use ..;` ends at its semicolon.
            b';' => test_attr = false,
            _ => {}
        }
        i += 1;
    }
    out
}

/// The built-in sums and their variants, each a column of `sum-names.tsv`.
const SUM_NAMES: [&str; 6] = ["Some", "None", "Ok", "Err", "Option", "Result"];

/// Whether a literal names a std export other than a [`SUM_NAMES`] word: its
/// text after an `@` and after a route's last `$`.
fn names_export(lit: &str, exports: &BTreeSet<String>) -> bool {
    let s = lit.strip_prefix('@').unwrap_or(lit);
    let s = s.rsplit('$').next().unwrap_or(s);
    exports.contains(s) && !SUM_NAMES.contains(&s)
}

/// The literals of a crate's sources outside test modules.
fn crate_literals(krate: &str) -> Vec<String> {
    let mut files = Vec::new();
    files_with(
        &repo_root().join("compiler").join(krate).join("src"),
        "rs",
        &mut files,
    );
    files.iter().flat_map(|f| literals(&read(f))).collect()
}

/// Holds `rows` to the pin `name`, which only shrinks: under `VYRN_PIN=write` a
/// row whose count grew, or a new row, refuses the write.
fn shrinking_pin(name: &str, header: &str, rows: Vec<(String, Vec<usize>)>) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/pins")
        .join(format!("{name}.tsv"));
    let pinned: BTreeMap<String, Vec<usize>> = std::fs::read_to_string(&file)
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .lines()
        .skip(1)
        .map(|l| {
            let mut cells = l.split('\t');
            let label = cells.next().unwrap_or_default().to_string();
            (label, cells.map(|c| c.parse().expect("a count")).collect())
        })
        .collect();
    if common::pin_write() && !pinned.is_empty() {
        let grown: Vec<String> = (rows.iter())
            .filter(|(label, counts)| {
                pinned.get(label).is_none_or(|was| {
                    counts.iter().zip(was).any(|(now, was)| now > was) || counts.len() != was.len()
                })
            })
            .map(|(label, counts)| format!("{label}: {counts:?} over {:?}", pinned.get(label)))
            .collect();
        assert!(
            grown.is_empty(),
            "tests/pins/{name}.tsv only shrinks; grow it by hand, with a reason:\n{}",
            grown.join("\n")
        );
    }
    common::pin(
        name,
        header,
        rows.iter()
            .map(|(label, counts)| common::pin_row(label, counts)),
    );
}

/// Pins the literals per crate that name a std export or a std path.
#[test]
fn the_std_name_census_only_shrinks() {
    let exports = std_exports();
    assert!(exports.contains("print"), "std/io exports print");
    let mut rows = Vec::new();
    for krate in CRATES {
        let (mut named, mut paths) = (0, 0);
        for lit in crate_literals(krate) {
            if lit.contains("std/") {
                paths += 1;
            } else if names_export(&lit, &exports) {
                named += 1;
            }
        }
        rows.push((krate.to_string(), vec![named, paths]));
    }
    shrinking_pin("std-names", "crate\tnames\tpaths", rows);
}

/// Pins the literals per crate that are exactly one of [`SUM_NAMES`].
#[test]
fn the_sum_name_census_only_shrinks() {
    let rows = (CRATES.iter())
        .map(|krate| {
            let lits = crate_literals(krate);
            let counts = SUM_NAMES.map(|n| lits.iter().filter(|l| *l == n).count());
            (krate.to_string(), counts.to_vec())
        })
        .collect();
    let header = format!("crate\t{}", SUM_NAMES.join("\t"));
    shrinking_pin("sum-names", &header, rows);
}

/// Pins the literals per crate that are exactly a prelude protocol's name: the
/// checker reads a protocol by its role (`prelude::Role`), not its spelling.
/// A table a test writes from Vyrn (`// Written by`) is the Vyrn's spelling,
/// and `vyrn-syntax`'s `"Fallible"` names a grammar rule.
#[test]
fn the_protocol_name_census_only_shrinks() {
    let names: Vec<&str> = (vyrn_frontend::prelude::PROTOCOLS.iter())
        .map(|p| p.name)
        .collect();
    let rows = (CRATES.iter())
        .map(|krate| {
            let mut files = Vec::new();
            files_with(
                &repo_root().join("compiler").join(krate).join("src"),
                "rs",
                &mut files,
            );
            let lits: Vec<String> = (files.iter().map(|f| read(f)))
                .filter(|src| !src.starts_with("// Written by"))
                .flat_map(|src| literals(&src))
                .collect();
            let counts = names.iter().map(|n| lits.iter().filter(|l| l == n).count());
            (krate.to_string(), counts.collect())
        })
        .collect();
    let header = format!("crate\t{}", names.join("\t"));
    shrinking_pin("protocol-names", &header, rows);
}

/// Pins the functions with no Vyrn body, per kind.
#[test]
fn the_postulate_census_only_shrinks() {
    let mut files = Vec::new();
    files_with(&repo_root().join("std"), "vyrn", &mut files);
    let (mut externs, mut intrinsics, mut empty, mut stubs) = (Vec::new(), Vec::new(), 0, 0);
    let mut clauses = 0;
    for f in &files {
        let src = read(f);
        let tokens = vyrn_frontend::lexer::lex(&src)
            .unwrap_or_else(|e| panic!("{} lexes: {}", f.display(), e.render()));
        let (program, _) = vyrn_frontend::parser::parse_accum(tokens);
        for func in &program.functions {
            let vyrn_frontend::ast::Body::Written(block) = &func.body else {
                continue;
            };
            if func.is_extern || func.is_intrinsic {
                let params = func.params.iter().filter(|p| p.clause.is_some()).count();
                clauses += params + usize::from(func.ret_clause.is_some());
            }
            if func.is_extern {
                externs.push(func.name.clone());
            } else if func.is_intrinsic {
                intrinsics.push(func.name.clone());
            } else if block.stmts.is_empty() {
                empty += 1;
            } else if matches!(block.stmts.first(),
                Some(vyrn_frontend::ast::Stmt::Expr(vyrn_frontend::ast::Expr::Call { name, .. }, _))
                    if name == "noBody")
            {
                stubs += 1;
            }
        }
    }
    let prelude = read(&repo_root().join("compiler/vyrn-frontend/src/prelude.vyrn"));
    let tokens = vyrn_frontend::lexer::lex(&prelude).expect("the prelude lexes");
    let (program, _) = vyrn_frontend::parser::parse_accum(tokens);
    let members = program.protocols.iter().flat_map(|p| &p.methods);
    clauses += members.filter(|m| m.clause.is_some()).count();
    let rows = vec![
        (
            "prelude row".to_string(),
            vec![vyrn_frontend::prelude::builtins().len()],
        ),
        ("intrinsic fn".to_string(), vec![intrinsics.len()]),
        ("extern fn".to_string(), vec![externs.len()]),
        ("empty std body".to_string(), vec![empty]),
        ("noBody stub".to_string(), vec![stubs]),
        ("postulated clause".to_string(), vec![clauses]),
    ];
    shrinking_pin("postulates", "kind\tcount", rows);
}
