//! Proved theorems that replace code where a program is built
//! (`vyrn_lower::join::swapped`).

use std::process::Command;

fn vyrn(args: &[&str]) -> String {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .current_dir(root)
        .env("VYRN_LEAK_CHECK", "1")
        .args(args)
        .output()
        .expect("vyrn runs");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {err}");
    String::from_utf8(out.stdout).expect("the output is UTF-8")
}

/// What the lines `//= ` of `source` say of the function below them.
fn expected(source: &str) -> Vec<(String, String)> {
    let mut said = Vec::new();
    let mut open = Vec::new();
    for l in source.lines() {
        if let Some(note) = l.strip_prefix("//= ") {
            open.push(note.to_string());
        } else if let Some(f) = l.strip_prefix("fn ") {
            let name = f.split(['(', '<']).next().unwrap_or_default();
            said.extend(open.drain(..).map(|n| (name.to_string(), n)));
        }
    }
    said
}

/// What `vyrn why --cost` says of theorems in `file`, without the lines' numbers.
fn told(file: &str) -> Vec<(String, String)> {
    let one = |l: &str| {
        let (head, note) = l.split_once(": the theorem ")?;
        let (name, _) = head.trim().split_once(": line ")?;
        Some((name.to_string(), note.to_string()))
    };
    vyrn(&["why", "--cost", file])
        .lines()
        .filter_map(one)
        .collect()
}

fn check(file: &str) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let source = std::fs::read_to_string(format!("{root}/{file}")).expect("the program");
    let (mut said, mut told) = (expected(&source), told(file));
    said.sort();
    told.sort();
    assert_eq!(told, said, "{file}");
}

#[test]
fn a_proved_theorem_replaces_the_code_that_costs_more() {
    check("examples/provedswaps.vyrn");
}

const HOSTILE: &str = "compiler/vyrn-cli/tests/swaps/hostile.vyrn";

#[test]
fn a_theorem_that_is_wrong_or_saves_nothing_replaces_no_code() {
    check(HOSTILE);
    assert_eq!(vyrn(&["run", HOSTILE]), "a 1!\nb 2!\na 1!\nb 2!\ntrue\n");
}

/// The functions made of a theorem's sides are the compiler's own.
#[test]
fn no_report_lists_the_sides_of_a_theorem() {
    for command in [&["why", "--cost"][..], &["emit-lowered"]] {
        let shown = vyrn(&[command, &[HOSTILE]].concat());
        assert!(!shown.contains("@left") && !shown.contains("@right"));
    }
}

/// The replaced call is gone from the program that is built.
#[test]
fn the_code_a_theorem_replaces_is_not_called() {
    let file = "examples/provedswaps.vyrn";
    let dump = vyrn(&["emit-lowered", file]);
    let temp = dump
        .split("\nfn temp(")
        .nth(1)
        .and_then(|b| b.split("\nfn ").next());
    assert!(!temp.expect("`temp`").contains("= fn mapped"));
}
