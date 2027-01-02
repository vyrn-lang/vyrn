//! `vyrn fmt`: the `--check` gate and the line-ending policy. `fmt` keeps a
//! file's line endings, CRLF or LF, so a canonical CRLF file is no diff under `--check`
//! and `fmt` never rewrites a whole file to flip its newlines. No clang needed.

use std::process::Command;

use crate::common;
use common::scratch;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

/// A canonically-formatted program (matches `vyrn fmt` output) with LF endings.
const CANON_LF: &str =
    "fn main() -> Int64 {\n    let x = if true { 1 } else { 2 }\n    return x\n}\n";

#[test]
fn check_passes_on_an_already_formatted_lf_file() {
    let dir = scratch("canon-lf");
    let file = dir.join("a.vyrn");
    std::fs::write(&file, CANON_LF).unwrap();
    let out = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CANON_LF);
}

#[test]
fn a_file_of_nothing_stays_as_it_is() {
    for text in ["", "\n"] {
        let style = vyrn_frontend::fmt::Style::default();
        let formatted = vyrn_frontend::fmt::fmt(text, &style);
        assert_eq!(formatted.map_err(|d| d.render()), Ok(String::new()));
    }
}

#[test]
fn check_flags_a_misformatted_file_without_writing() {
    let dir = scratch("misformatted");
    let file = dir.join("bad.vyrn");
    let messy = "fn  main()->Int64{\nlet   x=1\nreturn x\n}\n";
    std::fs::write(&file, messy).unwrap();
    let out = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    // Exit nonzero and the path is listed.
    assert_eq!(out.status.code(), Some(1));
    let listed = String::from_utf8_lossy(&out.stdout);
    assert!(listed.contains("bad.vyrn"), "stdout: {listed}");
    // --check writes nothing.
    assert_eq!(std::fs::read_to_string(&file).unwrap(), messy);
}

#[test]
fn check_does_not_flag_an_already_formatted_crlf_file() {
    // A Windows-authored file that is otherwise canonical round-trips with no diff.
    let dir = scratch("canon-crlf");
    let file = dir.join("crlf.vyrn");
    let canon_crlf = CANON_LF.replace('\n', "\r\n");
    std::fs::write(&file, &canon_crlf).unwrap();
    let out = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "CRLF file spuriously flagged; stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    // Byte-for-byte untouched (still CRLF).
    assert_eq!(std::fs::read(&file).unwrap(), canon_crlf.as_bytes());
}

#[test]
fn write_preserves_crlf_endings() {
    // A misformatted CRLF file is rewritten to canonical form and keeps CRLF endings.
    let dir = scratch("write-crlf");
    let file = dir.join("w.vyrn");
    let messy_crlf = "fn  main()->Int64{\r\nlet   x=1\r\nreturn x\r\n}\r\n";
    std::fs::write(&file, messy_crlf).unwrap();
    let out = vyrn().arg("fmt").arg(&file).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let after = std::fs::read_to_string(&file).unwrap();
    // Every line ends CRLF, none bare-LF.
    assert!(
        after.contains("\r\n"),
        "expected CRLF endings, got: {after:?}"
    );
    assert!(
        !after.replace("\r\n", "").contains('\n'),
        "found a bare LF: {after:?}"
    );
    // And it is canonical: a second --check passes.
    let recheck = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(recheck.status.code(), Some(0), "not idempotent under CRLF");
}

#[test]
fn a_vyx_component_is_left_alone() {
    // `fmt` skips a file that is not `.vyrn` or `.von`: lexed as a Vyrn module, a `.vyx`
    // template gains spaces
    // inside every tag and sentence (`< / p >`), and the re-lex invariant does not catch
    // it because the mangled text re-lexes to the same tokens.
    let dir = scratch("vyx-skip");
    let file = dir.join("Card.vyx");
    let source = "<script>\nfn  label()->String{return \"x\"}\n</script>\n\n<template>\n<p class=\"a\">One program. Three backends.</p>\n</template>\n";
    std::fs::write(&file, source).unwrap();

    let out = vyrn().arg("fmt").arg(&file).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        source,
        "fmt rewrote a .vyx template"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("formats only .vyrn and .von files"),
        "expected a note naming the skip, got: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // `--check` says nothing about a file it will not format, so a project with
    // components still passes the gate.
    let check = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(check.status.code(), Some(0));
}

/// A brace opened inside an open bracket is a continuation of the call, not a second step
/// in. `print(match e { .. })` is the shape: counting brackets puts the arms two levels in
/// and the `})` one.
#[test]
fn a_brace_inside_an_open_bracket_indents_one_level() {
    let dir = scratch("brace-in-bracket");
    let file = dir.join("a.vyrn");
    let src =
        "fn main() -> Int64 {\n    print(match 1 {\n        _ => \"x\",\n    })\n    return 0\n}\n\nimport { print } from \"std/io\"\n";
    std::fs::write(&file, src).unwrap();
    let out = vyrn()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
}

/// The rules stand in the nearest `vyrn.von` of each file, `skip` included, and a wrong
/// rule stops the file it is for.
#[test]
fn a_project_sets_the_rules_of_its_files() {
    let dir = scratch("rules");
    let written = |name: &str, text: &str| {
        let file = dir.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        file
    };
    let src = "fn main() -> Int64 {\n    return 0\n}\n";
    written(
        "two/vyrn.von",
        r#"import type { Project } from "std/project"
Project { format: Format { indent: 2, skip: ["made/**"] } }
"#,
    );
    written(
        "bad/vyrn.von",
        r#"import type { Project } from "std/project"
Project { format: Format { indnt: 2 } }
"#,
    );
    let plain = written("plain/a.vyrn", src);
    let two = written("two/src/a.vyrn", src);
    let made = written("two/made/a.vyrn", src);
    let bad = written("bad/a.vyrn", src);
    let out = vyrn()
        .arg("fmt")
        .args([&plain, &two, &made, &bad])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("bad/vyrn.von:2:35: record `Format` has no field `indnt`"),
        "{said}"
    );
    let read = |f| std::fs::read_to_string(f).unwrap();
    assert_eq!(read(&two), src.replace("    ", "  "));
    for kept in [&plain, &made, &bad] {
        assert_eq!(read(kept), src, "{}", kept.display());
    }
}
