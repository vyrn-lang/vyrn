//! Loops that make an array and loops that read it, joined where a program is built
//! (`vyrn_lower::join`).

use std::process::Command;

/// The example `file` and the core of the program built from it.
fn lowered(file: &str) -> (String, String) {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .current_dir(root)
        .args(["emit-lowered", file])
        .output()
        .expect("vyrn emit-lowered");
    assert!(out.status.success());
    let dump = String::from_utf8(out.stdout).expect("the dump is UTF-8");
    let source = std::fs::read_to_string(format!("{root}/{file}")).expect("the example");
    (source, dump)
}

/// The function the line `l` starts.
fn named(l: &str) -> Option<String> {
    Some(l.strip_prefix("fn ")?.split('(').next()?.to_string())
}

/// How the dump spells the calls that make a copy.
const COPIES: [&str; 3] = [
    "= builtin @keys(",
    "= reserved @copy(",
    "= reserved @copyParts(",
];

/// The example `file` says above each function how many arrays the built program makes
/// in it, itself or by a call.
fn check(file: &str, functions: usize) {
    let (source, dump) = lowered(file);
    counts(&source, &dump, &makes(&source), functions);
}

/// How the dump of `source` spells what makes an array.
fn makes(source: &str) -> Vec<String> {
    let lines = source.lines();
    let makers = lines.filter(|l| l.contains("-> Array<")).filter_map(named);
    let mut makes: Vec<String> = makers.map(|n| format!("= fn {n}(")).collect();
    let std = [
        "= make array()",
        "= fn String.split(",
        "= fn String.lines(",
        "= fn Mappable$Array$map(",
        "= fn Filterable$Array$filter(",
    ];
    makes.extend(std.map(String::from));
    makes
}

/// The line above each function of `source` says how many of the calls `makes` its body in
/// `dump` holds.
fn counts(source: &str, dump: &str, makes: &[String], functions: usize) {
    let lines: Vec<&str> = source.lines().collect();
    let made = |name: &str| {
        // A function given a lambda is dumped as the instance built for it.
        let heads = [format!("\nfn {name}("), format!("\nfn {name}__from0(")];
        let body = heads.iter().find_map(|h| dump.split(h.as_str()).nth(1));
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
    check("examples/joinedcalls.vyrn", 20);
}

#[test]
fn a_function_given_to_a_call_runs_in_the_joined_loop() {
    check("examples/joinedmaps.vyrn", 25);
}

#[test]
fn a_loop_that_stops_early_joins_the_code_that_makes_its_array() {
    check("examples/joinedexits.vyrn", 18);
}

#[test]
fn a_release_that_can_be_told_keeps_its_place() {
    let (source, dump) = lowered("examples/joinedreleases.vyrn");
    let mut all = makes(&source);
    all.extend(COPIES.map(String::from));
    counts(&source, &dump, &all, 9);
}

#[test]
fn an_array_that_is_only_counted_is_not_made() {
    check("examples/joinedcounts.vyrn", 13);
}

#[test]
fn a_copy_that_is_only_read_is_not_made() {
    let (source, dump) = lowered("examples/readinplace.vyrn");
    counts(&source, &dump, &COPIES.map(String::from), 23);
}
