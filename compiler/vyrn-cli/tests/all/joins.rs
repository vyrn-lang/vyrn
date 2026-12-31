//! Loops that make an array and loops that read it, joined where a program is built
//! (`vyrn_lower::join`).

use std::process::Command;

/// The example `file` says above each function how many arrays the built program makes
/// in it, itself or by a call.
fn check(file: &str, functions: usize) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .current_dir(root)
        .args(["emit-lowered", file])
        .output()
        .expect("vyrn emit-lowered");
    assert!(out.status.success());
    let dump = String::from_utf8(out.stdout).expect("the dump is UTF-8");
    let source = std::fs::read_to_string(format!("{root}/{file}")).expect("the example");
    let lines: Vec<&str> = source.lines().collect();
    let named = |l: &str| Some(l.strip_prefix("fn ")?.split('(').next()?.to_string());
    let makers = (lines.iter().filter(|l| l.contains("-> Array<"))).filter_map(|l| named(l));
    let mut makes: Vec<String> = makers.map(|n| format!("= fn {n}(")).collect();
    makes.extend(["= make array()", "= fn String.split(", "= fn String.lines("].map(String::from));
    let made = |name: &str| {
        let body = dump.split(&format!("\nfn {name}(")).nth(1);
        let body = body.and_then(|b| b.split("\nfn ").next());
        let body = body.unwrap_or_else(|| panic!("the dump holds no `{name}`"));
        makes.iter().map(|m| body.matches(m).count()).sum::<usize>()
    };
    let mut said = 0;
    for pair in lines.windows(2) {
        let left = pair[0]
            .strip_prefix("// ")
            .and_then(|l| l.split_once(" left: "));
        let (Some((left, why)), Some(name)) = (left, named(pair[1])) else {
            continue;
        };
        assert_eq!(made(&name).to_string(), left, "`{name}`: {why}");
        said += 1;
    }
    assert_eq!(said, functions);
}

#[test]
fn a_loop_that_pushes_joins_the_loop_that_reads() {
    check("examples/joinedloops.vyrn", 26);
}

#[test]
fn a_call_that_makes_an_array_joins_the_loop_that_reads() {
    check("examples/joinedcalls.vyrn", 16);
}
