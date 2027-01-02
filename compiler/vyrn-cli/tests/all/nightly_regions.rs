//! Every example with a region around each of its prints and loops. A region changes where memory
//! comes from and nothing that a program does, so what the example says stays the same on each
//! host, or the checker refuses the region and it goes again. Twenty times more regions run here
//! than in the examples themselves. `nightly.yml` runs it, as it takes minutes.

use crate::common::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

/// What may differ, and why. A row that no longer does fails the test.
const KNOWN: &[(&str, &str)] = &[
    (
        "entry_or_default",
        "a map key made in a region: row 102 of compiler-bugs.md",
    ),
    (
        "inplace",
        "a region calls `add` where `addAssign` would do, and its `add` prints",
    ),
    (
        "pushorder",
        "text made in a region and pushed into module state: row 102",
    ),
    ("readinplace", "a map key made in a region: row 102"),
    ("wordcount", "a map key made in a region: row 102"),
];

/// Where each region of `lines` opens and closes: a line of its own, or a loop.
fn places(lines: &[&str]) -> BTreeMap<usize, usize> {
    let mut out = BTreeMap::new();
    for (i, line) in lines.iter().enumerate() {
        let text = line.trim_start();
        let indent = &line[..line.len() - text.len()];
        let begins = |words: &[&str]| words.iter().any(|w| text.starts_with(w));
        if indent.is_empty() || text.contains("//") {
            continue;
        }
        if begins(&["print(", "printError("]) && text.ends_with(')') {
            out.insert(i, i);
        } else if begins(&["for ", "while "]) && text.ends_with('{') {
            let end = format!("{indent}}}");
            if let Some(n) = lines[i..].iter().position(|l| *l == end) {
                out.insert(i, i + n);
            }
        }
    }
    out
}

/// `lines` with a region at each of `at`.
fn with_regions(lines: &[&str], at: &BTreeMap<usize, usize>) -> String {
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    for (&from, &to) in at {
        if from == to {
            let text = lines[from].trim_start();
            let indent = &lines[from][..lines[from].len() - text.len()];
            out[from] = format!("{indent}region {{ {text} }}");
        } else {
            out[from] += " region {";
            out[to] += " }";
        }
    }
    out.join("\n")
}

/// How a run ended and what it printed.
fn said(out: &Output) -> (Option<i32>, String) {
    (out.status.code(), norm(&out.stdout))
}

/// What a region changes in the example `name`, and how many it took.
fn changed(dir: &Path, examples: &Path, name: &str) -> (Option<String>, usize) {
    let src = std::fs::read_to_string(examples.join(format!("{name}.vyrn"))).expect("read it");
    let lines: Vec<&str> = src.lines().collect();
    // The copy stands beside the example, whose imports it keeps.
    let file = examples.join(format!("zz_regions_{name}.vyrn"));
    struct Gone<'a>(&'a Path);
    impl Drop for Gone<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    let _gone = Gone(&file);
    let exe = dir.join(format!("{name}.exe"));
    let cli = |args: &[&Path]| {
        let mut c = vyrn();
        c.args(args).current_dir(examples).stdin(Stdio::null());
        c.output().expect("run vyrn")
    };
    let runs = |src: &str| {
        std::fs::write(&file, src).expect("write it");
        let engine = cli(&[Path::new("run"), &file]);
        let built = cli(&[Path::new("build"), &file, Path::new("-o"), &exe]);
        if !built.status.success() {
            return [said(&engine), (None, norm(&built.stderr))];
        }
        let mut native = Command::new(&exe);
        native.current_dir(examples).stdin(Stdio::null());
        let native = native.output().expect("run the build");
        let _ = std::fs::remove_file(&exe);
        [said(&engine), said(&native)]
    };
    let mut at = places(&lines);
    // Each refusal names a line, and the regions around it go.
    while !at.is_empty() {
        std::fs::write(&file, with_regions(&lines, &at)).expect("write it");
        let found = cli(&[Path::new("check"), &file]);
        if found.status.success() {
            break;
        }
        let says = norm(&found.stderr);
        let marked = format!("zz_regions_{name}.vyrn:");
        let refused: Vec<usize> = (says.split(&marked).skip(1))
            .filter_map(|t| t.split(':').next()?.parse().ok())
            .collect();
        let before = at.len();
        at.retain(|&from, &mut to| !refused.iter().any(|&l| (from + 1..=to + 1).contains(&l)));
        // An example that the checker refuses without a region too.
        if at.len() == before {
            return (None, 0);
        }
    }
    if at.is_empty() {
        return (None, 0);
    }
    let plain = runs(&src);
    // The time, or chance.
    if plain != runs(&src) {
        return (None, 0);
    }
    let with = runs(&with_regions(&lines, &at));
    let differs = (["engine", "native"].iter().zip(plain.iter().zip(&with)))
        .filter(|(_, (a, b))| a != b)
        .map(|(host, (a, b))| format!("{name}, {host}:\n{a:?}\n{b:?}\n"))
        .collect::<String>();
    ((!differs.is_empty()).then_some(differs), at.len())
}

#[test]
#[ignore = "minutes long: nightly.yml runs it"]
fn a_region_changes_nothing_an_example_says() {
    let dir = scratch("nightly-regions");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut names: Vec<String> = (std::fs::read_dir(&examples).expect("the examples"))
        .filter_map(|e| e.unwrap().file_name().into_string().ok())
        .filter_map(|n| Some(n.strip_suffix(".vyrn")?.to_string()))
        .filter(|n| !n.starts_with("zz_regions_"))
        .collect();
    names.sort();
    let (left, wrong) = (Mutex::new(names), Mutex::new(Vec::new()));
    let took = Mutex::new((0, 0));
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, usize::from) {
            scope.spawn(|| loop {
                let Some(name) = left.lock().unwrap().pop() else {
                    break;
                };
                let (found, regions) = changed(&dir, &examples, &name);
                let mut count = took.lock().unwrap();
                *count = (count.0 + usize::from(regions > 0), count.1 + regions);
                let known = KNOWN.iter().find(|k| k.0 == name);
                match (known, found) {
                    (None, Some(what)) => wrong.lock().unwrap().push(what),
                    (Some((_, why)), None) => {
                        let same = format!("{name} is the same again, take it out of KNOWN: {why}");
                        wrong.lock().unwrap().push(same);
                    }
                    _ => {}
                }
            });
        }
    });
    let (programs, regions) = took.into_inner().unwrap();
    println!("{regions} regions in {programs} examples");
    let mut wrong = wrong.into_inner().unwrap();
    wrong.sort();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(regions > 1000, "{regions} regions");
}
