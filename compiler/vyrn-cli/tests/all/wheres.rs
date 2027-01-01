//! What `where` rules and comparison chains do in a running program: how often an operand
//! is read, and what `validate` answers.

use std::process::Command;

use crate::common;

/// Runs `src` under the leak check and returns what it prints.
fn prints(name: &str, src: &str) -> String {
    let dir = common::scratch("wheres");
    let path = dir.join(format!("{name}.vyrn"));
    std::fs::write(&path, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&path)
        .env("VYRN_LEAK_CHECK", "1")
        .output()
        .expect("vyrn run");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!((out.status.code(), &*err), (Some(0), ""), "{name}");
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

/// An operator of the program's own is a call, so a chain that reads its answer twice
/// makes it once.
#[test]
fn a_chain_runs_an_operator_in_its_middle_once() {
    let src = r#"import { print } from "std/io"
type Step = { n: Int64 }
impl Add for Step {
    fn add(self, other: Step) -> Step {
        print("add")
        return Step { n: self.n + other.n }
    }
}
impl Ord for Step {
    fn less(self, other: Step) -> Bool { return self.n < other.n }
}
fn main() -> Int64 {
    let (one, two, nine) = (Step { n: 1 }, Step { n: 2 }, Step { n: 9 })
    print("\{one < one + two < nine}")
    print("\{two + two < one < nine}")
    print("\{one < two < two + two < nine}")
    return 0
}
"#;
    assert_eq!(
        prints("operator", src),
        "add\ntrue\nadd\nfalse\nadd\ntrue\n"
    );
}

/// A record whose fields have no rule of their own is checked field by field too, and a
/// rule that reads an element waits for the one that says it is there.
#[test]
fn validate_checks_a_record_whose_rule_reads_an_element() {
    let src = r#"import { print } from "std/io"
type Draft = { xs: Array<Int64> }
type Batch = { xs: Array<Int64> }
    where some: xs.length > 0
    where first: xs[0] == 1
fn said(xs: Array<Int64>) -> Unit {
    match validate<Batch>(Draft { xs: xs.copy() }) {
        Valid(b) => print("valid \{b.xs.length}"),
        Invalid(issues) => { for i in issues { print(i.rule) } }
    }
    for r in checkRules<Batch>(Draft { xs: xs.copy() }) {
        print("\{r.rule} \{match r.holds { Some(h) => "\{h}", None => "not checked" }}")
    }
}
fn main() -> Int64 {
    said([])
    said([2])
    said([1, 2])
    return 0
}
"#;
    assert_eq!(
        prints("element", src),
        "Batch.some\nBatch.some false\nBatch.first not checked\n\
         Batch.first\nBatch.some true\nBatch.first false\n\
         valid 2\nBatch.some true\nBatch.first true\n"
    );
}

/// An `Array<T, N>` has a `raw` form with the same length, and its checked elements keep
/// their order.
#[test]
fn validate_checks_each_element_of_an_array_of_a_fixed_length() {
    let src = r#"import { print } from "std/io"
type Port = Int64 where low: value < 100
type Pair = { at: Array<Port, 3> }
type Draft = { at: Array<Int64, 3> }
fn main() -> Int64 {
    for n in [1, 200] {
        match validate<Pair>(Draft { at: [n, 7, 8] }) {
            Valid(p) => print("valid \{p.at[0]} \{p.at[1]} \{p.at[2]}"),
            Invalid(issues) => { for i in issues { print("\{i.path} \{i.rule}") } }
        }
    }
    return 0
}
"#;
    assert_eq!(prints("fixed", src), "valid 1 7 8\nat[0] Port.low\n");
}

/// An `Issue` holds a `Map`, whose runtime functions a program that writes no map links by
/// the name `Issue` alone.
#[test]
fn a_program_that_only_names_issue_links_what_its_map_calls() {
    let src = r#"import { print } from "std/io"
fn said(issues: Array<Issue>) -> Int64 {
    for i in issues {
        print(i)
        print("\{i == i.copy()}")
    }
    return issues.length
}
fn main() -> Int64 { return said([]) }
"#;
    assert_eq!(prints("issue", src), "");
}
