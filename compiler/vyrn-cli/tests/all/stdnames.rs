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
//! an `intrinsic fn`, an `extern fn`, a prelude protocol member or a member of
//! a std protocol a built-in impl implements is a postulated clause: no body
//! proves it.
//! `tests/pins/postulates.tsv` counts them per kind.
//!
//! Both pins only shrink: `VYRN_PIN=write` rewrites a pin whose counts fell and
//! refuses one whose counts grew. Grow a pin by hand, with a reason.

use crate::common;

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
    let (mut clauses, mut axioms) = (0, 0);
    for f in &files {
        let src = read(f);
        let tokens = vyrn_frontend::lexer::lex(&src)
            .unwrap_or_else(|e| panic!("{} lexes: {}", f.display(), e.render()));
        let (program, _) = vyrn_frontend::parser::parse_accum(tokens);
        axioms += (program.theorems.iter()).filter(|t| t.is_intrinsic).count();
        // A built-in type's protocol member, as `Map`'s `atSet`, is no
        // function of the module.
        // A clause the logic proves of its model is no postulate
        // (`vyrn_lower::factcert::MODELED`, which a vyrn-lower test checks).
        let modeled = |i: &vyrn_frontend::ast::ImplBlock, f: &vyrn_frontend::ast::Function| {
            let key = vyrn_frontend::types::built_in_key(&i.ty);
            (vyrn_lower::MODELED.iter()).any(|m| Some(m.owner) == key && m.member == f.name)
        };
        let members = (program.impls.iter())
            .flat_map(|i| (i.methods.iter().chain(&i.places)).map(move |f| (i, f)));
        for (i, func) in members.filter(|(_, f)| f.is_intrinsic && !program.functions.contains(f)) {
            let params = func.params.iter().filter(|p| p.clause.is_some()).count();
            let ret = func.ret_clause.is_some() && !modeled(i, func);
            clauses += params + usize::from(ret);
        }
        // A protocol std/builtins declares states each clause once for every
        // built-in impl of it, as `Resizable.push` does for each array.
        let built_in = |p: &str| {
            program
                .impls
                .iter()
                .any(|i| i.protocol == p && i.is_built_in())
        };
        let stated = program.protocols.iter().filter(|p| built_in(&p.name));
        clauses += (stated.flat_map(|p| &p.methods))
            .filter(|m| m.clause.is_some())
            .count();
        for func in &program.functions {
            let vyrn_frontend::ast::Body::Written(block) = &func.body else {
                continue;
            };
            if func.is_extern || func.is_intrinsic {
                let params = func.params.iter().filter(|p| p.clause.is_some()).count();
                let owned = vyrn_frontend::ast::owner_of(&func.name);
                let modeled =
                    (vyrn_lower::MODELED.iter()).any(|m| owned == Some((m.owner, m.member)));
                clauses += params + usize::from(func.ret_clause.is_some() && !modeled);
            }
            if func.is_extern {
                externs.push(func.name.clone());
            } else if func.is_intrinsic {
                intrinsics.push(func.name.clone());
            } else if block.stmts.is_empty() && func.proof.is_empty() && func.rules.is_none() {
                // An empty body with a proof is a theorem of its parameters
                // as they stand, which the prover checks: no postulate. A
                // proposition of no rules is `False`.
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
        ("intrinsic theorem".to_string(), vec![axioms]),
    ];
    shrinking_pin("postulates", "kind\tcount", rows);
}

/// The source of `rel` under the repo root up to its first `#[cfg(test)]`, as
/// `(enclosing fn, line)` pairs. A line belongs to the last `fn` above it.
fn fn_lines(rel: &str) -> Vec<(String, String)> {
    let src = read(&repo_root().join(rel));
    let body = src.split("#[cfg(test)]").next().unwrap_or_default();
    let mut f = String::new();
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim_start();
        let t = t.strip_prefix("export ").unwrap_or(t);
        let t = t
            .strip_prefix("pub(crate) ")
            .or_else(|| t.strip_prefix("pub "))
            .unwrap_or(t);
        let t = t.strip_prefix("const ").unwrap_or(t);
        if let Some(rest) = t.strip_prefix("fn ") {
            f = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
        }
        if !line.trim_start().starts_with("//") {
            out.push((f.clone(), line.to_string()));
        }
    }
    out
}

/// How often `line` holds `head` followed by one decimal digit and `tail`.
fn digit_between(line: &str, head: &str, tail: &str) -> usize {
    line.match_indices(head)
        .filter(|(i, _)| {
            let rest = &line[i + head.len()..];
            rest.starts_with(|c: char| c.is_ascii_digit()) && rest[1..].starts_with(tail)
        })
        .count()
}

/// A built-in type's layout stated by hand: one row per family, the count of
/// literals that encode a header field's index or offset, a block's size, a
/// tag's place, or a layout rule, in Rust and in `std/runtime`. A use of a
/// named constant or helper reads the one home and is not counted.
/// `prelude::layouts`, written from the `intrinsic type` declarations, is the
/// home the families shrink into.
#[test]
fn the_layout_census_only_shrinks() {
    const LAYOUT: &str = "compiler/vyrn-frontend/src/layout.rs";
    const DIRECT: &str = "compiler/vyrn-codegen/src/direct.rs";
    let count = |rel: &str, hit: &dyn Fn(&str, &str) -> usize| -> usize {
        fn_lines(rel).iter().map(|(f, l)| hit(f, l)).sum()
    };
    let any = |l: &str, pats: &[&str]| pats.iter().map(|p| l.matches(p).count()).sum::<usize>();
    let starts =
        |l: &str, pats: &[&str]| usize::from(pats.iter().any(|p| l.trim_start().starts_with(p)));
    let arms = [
        "Str", "Array", "Stream", "Map", "Record", "Enum", "Fn", "Named",
    ];
    let mut rows: Vec<(&str, usize)> = vec![
        (
            "R1 shape arms",
            count(LAYOUT, &|f, l| {
                let t = l.trim_start();
                let head = t
                    .strip_prefix("Type::")
                    .map(|r| r.split(|c: char| !c.is_alphanumeric()).next().unwrap_or(""));
                usize::from(
                    f == "shape_of"
                        && t.contains("=>")
                        && !t.contains("header(")
                        && head.is_some_and(|h| arms.contains(&h)),
                )
            }),
        ),
        (
            "R1 layout rules",
            count(LAYOUT, &|_, l| {
                starts(
                    l,
                    &[
                        "pub fn in_layout_order",
                        "fn variant_slots_of",
                        "fn enum_slots_of",
                    ],
                )
            }),
        ),
        (
            "R1 sum payload rule",
            count(LAYOUT, &|_, l| {
                starts(l, &["pub fn payload_words", "pub fn payload_boxed"])
            }),
        ),
        (
            "R1 hand-built shapes",
            count(DIRECT, &|_, l| any(l, &["Shape::Struct(", "Shape::Array("])),
        ),
        (
            "R2 literal field index",
            count(DIRECT, &|_, l| digit_between(l, "fields[", "]")),
        ),
        (
            "R3 type-keyed header index",
            count(DIRECT, &|_, l| {
                let t = l.trim_start();
                usize::from(
                    t.starts_with("Type::App(Head::Intrinsic(")
                        && (digit_between(t, "=> ", ",") + digit_between(t, ", ", "),")) > 0,
                )
            }),
        ),
        (
            "R5 sum tag word",
            count(DIRECT, &|_, l| any(l, &["Load(at(0))", "Store(at(0))"])),
        ),
        (
            "R6 literal block bytes",
            count(DIRECT, &|_, l| {
                ["I32Const(", "I64Const("]
                    .iter()
                    .map(|h| {
                        ["4)", "8)", "16)", "24)", "32)"]
                            .iter()
                            .map(|n| l.matches(&format!("{h}{n}")).count())
                            .sum::<usize>()
                    })
                    .sum::<usize>()
                    + l.matches(".copy(16)").count()
            }),
        ),
        (
            "R7 runtime heap map in Rust",
            count(DIRECT, &|_, l| starts(l, &["const ARENA_ON: u32 = 4"]))
                + count("compiler/vyrn-codegen/src/wasm.rs", &|_, l| {
                    starts(l, &["const HEAP_HEADER_BYTES: u32 = 8"])
                }),
        ),
        (
            "R8 map key column",
            count(DIRECT, &|f, l| {
                let t = l.trim_start();
                usize::from(
                    (f == "kind" || f == "stride") && t.starts_with("MapKey::") && t.contains("=>"),
                )
            }),
        ),
    ];
    // `std/runtime`: a load or store at a header variable plus a literal offset.
    // The allocator, the audit and the region arena lay out their own blocks.
    let mut vyrn = [0usize; 5];
    for (f, l) in fn_lines("std/runtime.vyrn") {
        if l.contains("heap + 476") || l.contains("base + 8772") {
            vyrn[4] += 1;
        }
        let own = ["audit", "malloc", "free", "classSize", "arena", "region"];
        if f.is_empty() || own.iter().any(|o| f.starts_with(o)) {
            continue;
        }
        if f == "mapKeyStride" {
            vyrn[3] += ["return 8", "return 4", "return klen"]
                .iter()
                .filter(|r| l.contains(*r))
                .count();
        }
        vyrn[0] += l.matches("copy(dst, src, 24)").count();
        for access in [
            "load32(", "load64(", "store32(", "store64(", "load8(", "store8(",
        ] {
            for (i, _) in l.match_indices(access) {
                let rest = &l[i + access.len()..];
                let var: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
                let after = rest[var.len()..].trim_start();
                let off = after
                    .strip_prefix("+ ")
                    .map(|r| r.split(|c: char| !c.is_ascii_digit()).next().unwrap_or(""));
                let bare = after.starts_with(',') || after.starts_with(')');
                let header = bare || matches!(off, Some("4" | "8" | "16" | "24"));
                if !header {
                    continue;
                }
                if f.starts_with("map") && var == "hdr" {
                    vyrn[1] += 1;
                } else if f == "saPush" && var == "hdr" {
                    vyrn[2] += 1;
                } else if ["src", "dst", "xs", "h", "boxed", "dest"].contains(&var.as_str())
                    && matches!(off, None | Some("8" | "16"))
                {
                    vyrn[0] += 1;
                }
            }
        }
    }
    for (label, n) in [
        "V Array",
        "V Map",
        "V SmallArray",
        "V map key column",
        "V heap map",
    ]
    .into_iter()
    .zip(vyrn)
    {
        rows.push((label, n));
    }
    let mut rows: Vec<(String, Vec<usize>)> = rows
        .into_iter()
        .map(|(l, n)| (l.to_string(), vec![n]))
        .collect();
    // Each std module's calls of the `std/mem` intrinsics it imports, so a reader
    // beyond the loader's audience shows in review.
    let mut modules: Vec<_> = std::fs::read_dir(repo_root().join("std"))
        .expect("the std tree")
        .map(|e| {
            e.expect("a std entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|f| f.ends_with(".vyrn"))
        .collect();
    modules.sort();
    for file in modules {
        let rel = format!("std/{file}");
        let src = read(&repo_root().join(&rel));
        let Some(names) = src
            .split_once("} from \"std/mem\"")
            .and_then(|(head, _)| head.rsplit_once("import {"))
            .map(|(_, list)| list)
        else {
            continue;
        };
        let names: Vec<&str> = names
            .split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .collect();
        let calls = (fn_lines(&rel).iter())
            .filter(|(f, _)| !f.is_empty())
            .map(|(_, l)| {
                (l.match_indices('('))
                    .filter(|(i, _)| {
                        let word = l[..*i].rsplit(|c: char| !c.is_alphanumeric()).next();
                        word.is_some_and(|w| names.contains(&w))
                    })
                    .count()
            })
            .sum();
        rows.push((
            format!("M std/mem calls in {}", rel.trim_end_matches(".vyrn")),
            vec![calls],
        ));
    }
    shrinking_pin("layout-facts", "family\tcount", rows);
}
