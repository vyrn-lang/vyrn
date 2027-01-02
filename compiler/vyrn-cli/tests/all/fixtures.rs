//! Every example, run as compiled wasm in the embedded engine, against its
//! recorded `examples/expected/<name>.stdout`, `.stderr` and `.exit`.
//!
//! It needs no clang and no external `wasmtime`, and a divergence names the line.
//! The route records its own expectation, so this proves the answer has not moved
//! since a human reviewed it, not that it is right.
//!
//! `VYRN_FIXTURES` unset compares; `VYRN_FIXTURES=write` replaces the recorded
//! files. Write only when an example's output is meant to change, and commit the
//! files beside the change so the diff is reviewed.
//!
//! Then the same of each example as `vyrn build --quick` writes it, on a machine that
//! `vyrn-x64` writes programs for: with the addresses of `std/runtime/memory`, and with ones of 64
//! bits, which no program has by default yet.
//!
//! Examples run under the corpus conventions (tests/common) and are named by their
//! bare name, so a diagnostic that quotes the path is the same in every checkout.
//! Refusals and `WASM_ONLY` programs are compared like the rest: the embedded host
//! answers an `extern` with the recorded refusal.

use crate::common;
use common::*;
use std::path::PathBuf;

fn expected_dir() -> PathBuf {
    examples_dir().join("expected")
}

/// Prints the sizes of the allocator's blocks, which hold addresses.
const SHOWS_ITS_WIDTH: &str = "mallocround.vyrn";

/// A copy of std in `dir` whose addresses have 64 bits.
fn wide_std(dir: &std::path::Path) -> PathBuf {
    let std = dir.join("std");
    copy_dir(&examples_dir().join("../std"), &std);
    let mem = std.join("runtime/memory.vyrn");
    let mut text = std::fs::read_to_string(&mem).expect("read std/runtime/memory");
    for (name, narrow, wide) in [("Addr", "Int32", "Int64"), ("UAddr", "UInt32", "UInt64")] {
        let line = |of| format!("export type {name} = {of}\n");
        assert!(
            text.contains(&line(narrow)),
            "std/runtime/memory says what {name} is"
        );
        text = text.replace(&line(narrow), &line(wide));
    }
    std::fs::write(&mem, text).expect("write std/runtime/memory");
    std
}

#[test]
#[ignore = "compiles and runs the whole corpus; the `fixtures` job runs it: cargo test -p vyrn-cli --test all -- --ignored fixtures::"]
fn every_example_prints_what_was_recorded() {
    let dir = examples_dir();
    let write = match std::env::var("VYRN_FIXTURES").as_deref() {
        Ok("write") => true,
        Ok(other) => panic!("VYRN_FIXTURES must be unset or `write`, got `{other}`"),
        Err(_) => false,
    };
    let expected = expected_dir();
    if write {
        std::fs::create_dir_all(&expected).unwrap();
    }

    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no examples found in {}", dir.display());

    let mut failures: Vec<String> = Vec::new();
    let mut compared = 0usize;
    let quick = vyrn_x64::target::Arch::HERE.is_some() && !write;
    let scratch = scratch("fixtures-quick");
    let built = scratch.join("built.exe");
    let wide = quick.then(|| wide_std(&scratch));
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().to_string();
    for path in &names {
        let stem = expected.join(path.file_stem().unwrap());
        let files = ["stdout", "stderr", "exit"].map(|x| stem.with_extension(x));
        let of = |mut cmd: std::process::Command| {
            cmd.args(read_args(&path.with_extension("args")));
            let out = run_io(cmd, &dir, &path.with_extension("stdin"));
            let code = (out.status.code()).map_or("none".to_string(), |c| c.to_string());
            [norm(&out.stdout), norm(&out.stderr), code]
        };
        let mut run = vyrn();
        run.arg("run").arg(name(path));
        let said = of(run);
        if write {
            for (file, text) in files.iter().zip(&said) {
                let end = if file.extension().is_some_and(|x| x == "exit") {
                    "\n"
                } else {
                    ""
                };
                std::fs::write(file, format!("{text}{end}")).unwrap();
            }
            eprintln!("wrote {}  (exit {})", name(path), said[2]);
            compared += 1;
            continue;
        }
        let mut want = files.map(|p| {
            std::fs::read(&p).map(|b| norm(&b)).unwrap_or_else(|e| {
                panic!("{}: {e} — record with VYRN_FIXTURES=write", p.display())
            })
        });
        want[2].truncate(want[2].trim_end().len());
        let mut runs = vec![("run", said)];
        if quick {
            let build = |wide: Option<&PathBuf>| {
                let mut build = vyrn();
                build.args(["build", "--quick"]).arg(name(path));
                if let Some(std) = wide {
                    // std's recorded proofs are of the other width.
                    build.env("VYRN_STD", std).env("VYRN_CHECKS", "keep");
                    build.env("HOME", &scratch).env("USERPROFILE", &scratch);
                }
                let build = build.arg("-o").arg(&built).current_dir(&dir).output();
                let build = build.expect("build");
                let notes = norm(&build.stderr);
                // The record of a run holds what its build said, or all of a refusal.
                match build.status.success() {
                    true => {
                        let [out, err, code] = of(std::process::Command::new(&built));
                        [out, notes + &err, code]
                    }
                    false => [norm(&build.stdout), notes, "1".to_string()],
                }
            };
            runs.push(("quick build", build(None)));
            if let Some(std) = wide.as_ref().filter(|_| name(path) != SHOWS_ITS_WIDTH) {
                runs.push(("quick build of 64 bits", build(Some(std))));
            }
        }
        let before = failures.len();
        for (how, said) in &runs {
            if *said == want {
                continue;
            }
            // A trap's message can sit past the first line that differs (#444).
            let whole = match said[1] == want[1] {
                true => String::new(),
                false => format!("  its whole stderr:\n{}", said[1]),
            };
            let differs = |what, k: usize| {
                first_diff(what, "recorded", &want[k], how, &said[k]).unwrap_or_default()
            };
            failures.push(format!(
                "{}: DIVERGED from the recorded output\n  exit: recorded {} vs {how} {}\n{}{}{whole}",
                name(path),
                want[2],
                said[2],
                differs("stdout", 0),
                differs("stderr", 1),
            ));
        }
        if failures.len() == before {
            compared += 1;
            eprintln!("ok    {}", name(path));
        }
    }
    eprintln!(
        "\nfixtures: {compared} {}, {} failed",
        if write { "recorded" } else { "compared" },
        failures.len()
    );
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// A module has one instance per process, and `vyrn test` is one process, so a
/// body reads what an earlier body wrote.
#[test]
fn module_state_is_shared_across_test_bodies() {
    let dir = scratch("module-state");
    let probe = dir.join("state.vyrn");
    std::fs::write(
        &probe,
        r#"let mut counter = 0

test "the first body writes the module's state" {
    counter = counter + 1
    assertEq(counter, 1)
}

test "the second body sees what the first wrote" {
    counter = counter + 1
    assertEq(counter, 2)
}
import { assertEq } from "std/assert"
"#,
    )
    .expect("write the program");
    let out = vyrn()
        .arg("test")
        .arg(&probe)
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "the run:\n{text}");
    assert!(text.contains("2 passed, 0 failed"), "the run:\n{text}");
}

/// A built module jumps through a table where a run tests one constant after the other, so
/// both give the same arm for each value: inside the table, in a gap of it, and past each end,
/// with the bits that an index of 32 bits has no room for.
#[test]
fn a_match_through_a_table_takes_the_arm_the_tests_take() {
    let dir = scratch("match-table");
    let program = dir.join("arms.vyrn");
    std::fs::write(
        &program,
        r#"import { print } from "std/io"

fn named(n: Int64) -> String {
    return match n {
        -3 => "three below",
        -1 => "one below",
        0 => "none",
        4 => "four",
        2 => "two",
        _ => "other",
    }
}

fn first(ns: Array<Int64>) -> Int64 {
    let mut passed = 0
    for n in ns {
        match n {
            7 => { continue }
            8 => { passed += 1 }
            9 => {
                if passed > 1 {
                    return passed
                }
                passed += 10
            }
            10 => { break }
            12 => {
                match passed {
                    0 => { passed = 5 }
                    1 => { return 100 }
                    2 => { break }
                    3 => { passed = 6 }
                    _ => { continue }
                }
            }
            _ => {}
        }
        passed += 1
    }
    return -passed
}

fn kind(b: UInt8) -> Int64 {
    let mut k = 0
    match b {
        0 => { k = 1 }
        'a' => { k = 2 }
        'b' => { k = 3 }
        'c' => { k = 4 }
        'e' => { k = 5 }
        'f' => { k = 6 }
        255 => { k = 7 }
        _ => {}
    }
    return k
}

fn main() -> Int64 {
    let top = 9223372036854775807
    for n in [-4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 4294967296, 4294967298, -4294967295, top, -top - 1] {
        print("\{n} \{named(n)}")
    }
    for ns in [[7, 8, 8, 9], [9, 10, 8], [12, 12], [8, 7, 12], [11, 12, 8], [8, 12], []] {
        print("\{first(ns)}")
    }
    for b in 0..256 {
        let k = kind(UInt8(b))
        if k != 0 {
            print("\{b} \{k}")
        }
    }
    return 0
}
"#,
    )
    .expect("write the program");
    let wat = said(vyrn().arg("emit-wat").arg(&program));
    assert_eq!(wat.matches("br_table").count(), 3, "{wat}");
    let run = runs_and_builds_alike(&program);
    assert!(run.contains("4294967298 other"), "{run}");
}

/// The main function gives a value while the release of a local, which stands in it, leaves
/// early: the jump out of that took the value from the code after it.
#[test]
fn a_value_stays_under_a_block_left_early() {
    let dir = scratch("value-under");
    let program = dir.join("under.vyrn");
    std::fs::write(
        &program,
        r#"import { print } from "std/io"

type Held = { id: Int64 }

let mut count = 0

impl Owned for Held {
    fn release(consume self) {
        if self.id == 0 {
            return
        }
        ended(self.id)
    }
}

fn ended(id: Int64) {
    if id > 1000 {
        print("far")
    }
    count = count + id
}

fn held(id: Int64) -> Held {
    return Held { id: id }
}

fn code() -> Int64 {
    let a = held(count + 1)
    let b = held(count)
    return 7
}

fn main() -> Int64 {
    print(code())
    print(count)
    return 0
}
"#,
    )
    .expect("write the program");
    assert_eq!(runs_and_builds_alike(&program), "7\n1\n");
}

fn said(cmd: &mut std::process::Command) -> String {
    let out = cmd.output().expect("run");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    norm(&out.stdout)
}

/// What `program` prints under `vyrn run`, which the quick build prints too.
fn runs_and_builds_alike(program: &std::path::Path) -> String {
    let run = said(vyrn().arg("run").arg(program));
    if vyrn_x64::target::Arch::HERE.is_some() {
        let built = program.with_extension("exe");
        said(
            (vyrn().args(["build", "--quick"]).arg(program))
                .arg("-o")
                .arg(&built),
        );
        assert_eq!(said(&mut std::process::Command::new(&built)), run);
    }
    run
}
