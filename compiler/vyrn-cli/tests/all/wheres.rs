//! What `where` rules and comparison chains do in a running program: how often an operand
//! is read.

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
