//! Hashes the wasm the direct backend emits for every example `vyrn check`
//! accepts, against `tests/pins/wasm-sha256.tsv`. CI runs it with `check` on
//! every platform, so output that depends on the host (a `HashMap` walk, a
//! platform `usize`, a baked-in path) fails on the leg where it differs.
//!
//! `VYRN_WASM_MANIFEST`: unset writes the manifest to scratch only; `check` also
//! compares with the committed one; `write` also replaces it.
//!
//! Examples are built by bare file name from `examples/`: a generated module's
//! symbol map keys on the path the loader was given.

use crate::common;
use common::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vyrn_frontend::hash::sha256_hex;

const HEADER: &str = "# sha256 of the wasm the direct backend emits, one row per example.\n\
                      # regenerate: VYRN_WASM_MANIFEST=write cargo test -p vyrn-cli --test all -- --ignored wasmhash::\n";

fn committed_manifest() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pins/wasm-sha256.tsv")
}

/// `name -> sha256`.
fn rows(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (name, hash) = l.split_once('\t').expect("name<TAB>sha256");
            (name.to_string(), hash.to_string())
        })
        .collect()
}

#[test]
#[ignore = "builds every example to wasm; run explicitly: cargo test -p vyrn-cli --test all -- --ignored wasmhash::"]
fn every_example_emits_the_recorded_wasm() {
    let mode = std::env::var("VYRN_WASM_MANIFEST").unwrap_or_default();
    assert!(
        matches!(mode.as_str(), "" | "check" | "write"),
        "VYRN_WASM_MANIFEST must be unset, `check` or `write`, not {mode:?}"
    );
    let dir = examples_dir();
    let out = scratch("wasmhash");

    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .filter(|n| !EXPECTED_CHECK_FAILURE.iter().any(|(r, ..)| r == n))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no examples found in {}", dir.display());

    let mut got = BTreeMap::new();
    let mut failures = Vec::new();
    for name in &names {
        let module = out.join(format!("{name}.wasm"));
        let build = vyrn()
            .current_dir(&dir)
            .arg("build")
            .arg(name)
            .arg("--target")
            .arg("wasm")
            .arg("-o")
            .arg(&module)
            .output()
            .expect("build wasm");
        if !build.status.success() {
            failures.push(format!(
                "{name}: wasm build failed:\n{}",
                norm(&build.stderr)
            ));
            continue;
        }
        got.insert(name.clone(), sha256_hex(&std::fs::read(&module).unwrap()));
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));

    let mut text = HEADER.to_string();
    for (name, hash) in &got {
        text.push_str(&format!("{name}\t{hash}\n"));
    }
    std::fs::write(out.join("wasm-sha256.tsv"), &text).unwrap();

    match mode.as_str() {
        "write" => std::fs::write(committed_manifest(), &text).unwrap(),
        "check" => {
            let want =
                rows(&std::fs::read_to_string(committed_manifest()).expect("committed manifest"));
            let mut diff = Vec::new();
            for name in want
                .keys()
                .chain(got.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                match (want.get(name), got.get(name)) {
                    (Some(w), Some(g)) if w != g => {
                        diff.push(format!("{name}: recorded {w}, emitted {g}"))
                    }
                    (Some(_), None) => diff.push(format!("{name}: recorded, not in the corpus")),
                    (None, Some(_)) => diff.push(format!("{name}: in the corpus, not recorded")),
                    _ => {}
                }
            }
            assert!(
                diff.is_empty(),
                "the emitted wasm differs from tests/pins/wasm-sha256.tsv on {} of {} examples:\n  {}\n\
                 if the direct backend changed on purpose, regenerate with VYRN_WASM_MANIFEST=write",
                diff.len(),
                got.len(),
                diff.join("\n  ")
            );
        }
        _ => {}
    }
    eprintln!("wasmhash: {} examples hashed", got.len());
}

/// `src` with each theorem and each `proof` block blank, its lines kept, and
/// how many that is.
fn erased(src: &str) -> (String, usize) {
    use vyrn_frontend::lexer::{lex, Tok};
    let toks = lex(src).expect("the root lexes");
    let is = |i: usize, word: &str| matches!(&toks[i].tok, Tok::Ident(n) if **n == *word);
    // The token after the brace group that opens at `i`.
    let after = |mut i: usize| {
        let mut depth = 0;
        loop {
            match toks[i].tok {
                Tok::LBrace => depth += 1,
                Tok::RBrace => depth -= 1,
                _ => {}
            }
            i += 1;
            if depth == 0 {
                return i;
            }
        }
    };
    let (mut cuts, mut i, mut depth) = (Vec::new(), 0, 0);
    while i < toks.len() {
        let theorem = depth == 0 && is(i, "theorem");
        let proof = is(i, "proof") && toks[i + 1].tok == Tok::LBrace;
        if theorem || proof {
            let from = i - usize::from(theorem && i > 0 && toks[i - 1].tok == Tok::Export);
            let open = (i..).find(|i| toks[*i].tok == Tok::LBrace).unwrap();
            i = after(open);
            cuts.push(((toks[from].line, toks[from].col), toks[i - 1].end));
            continue;
        }
        match toks[i].tok {
            Tok::LBrace => depth += 1,
            Tok::RBrace => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    let mut out = String::new();
    for (l, line) in src.lines().enumerate() {
        for (c, ch) in line.chars().enumerate() {
            let at = (l + 1, c + 1);
            let cut = cuts.iter().any(|(from, to)| *from <= at && at < *to);
            out.push(if cut { ' ' } else { ch });
        }
        out.push('\n');
    }
    (out, cuts.len())
}

/// What a program compiles to with its theorems and `proof` blocks blank.
#[derive(Debug, PartialEq)]
enum Erased {
    Same,
    /// The proof is why a check is gone, so without it there is more code.
    Longer,
    /// The proof is why a clause holds, so without it the program is refused.
    Refused,
}

/// A proof is no code: each example with a theorem or a `proof` block emits
/// the module it emits without them, but where a check or a clause rests on
/// one.
#[test]
fn theorems_and_proofs_emit_no_wasm() {
    let rests = [
        ("search.vyrn", Erased::Longer),
        ("snocsorted.vyrn", Erased::Refused),
        ("sumoddloop.vyrn", Erased::Refused),
    ];
    let out = scratch("erasure");
    let build = |src: &str, name: &str| {
        let (root, module) = (out.join(name), out.join(format!("{name}.wasm")));
        std::fs::write(&root, src).unwrap();
        let mut build = vyrn();
        build
            .arg("build")
            .arg(&root)
            .args(["--target", "wasm", "-o"]);
        let ok = build.arg(&module).output().expect("build wasm");
        ok.status.success().then(|| std::fs::read(&module).unwrap())
    };
    let mut roots = 0;
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(examples_dir()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|x| x != "vyrn") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let src = std::fs::read_to_string(&path).unwrap();
        let has = ["theorem ", "proof {"].iter().any(|w| src.contains(w));
        let (bare, cuts) = if has { erased(&src) } else { continue };
        if cuts == 0 {
            continue;
        }
        roots += 1;
        let whole = build(&src, &name).unwrap_or_else(|| panic!("{name} builds"));
        let got = match build(&bare, &name) {
            None => Erased::Refused,
            Some(bare) if bare == whole => Erased::Same,
            Some(bare) => {
                assert!(bare.len() > whole.len(), "{name} is longer with its proof");
                Erased::Longer
            }
        };
        let want = rests.iter().find(|(n, _)| *n == name).map(|(_, e)| e);
        if got != *want.unwrap_or(&Erased::Same) {
            wrong.push(format!("{name}: {got:?}"));
        }
    }
    assert!(roots > rests.len(), "no example has a proof");
    assert!(wrong.is_empty(), "{wrong:?}");
}
