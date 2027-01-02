//! The `vyrn` command's own flags: `--version`, `-V`, `--help`, `-h` and `--profile`.

use std::process::Command;

use crate::common;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

/// A package manager reads exit 0, one line on stdout, and the crate's version from
/// `CARGO_PKG_VERSION`, not a second copy of the number.
#[test]
fn version_prints_the_crate_version_and_exits_zero() {
    for flag in ["--version", "-V"] {
        let out = vyrn().arg(flag).output().expect("vyrn --version");
        assert_eq!(out.status.code(), Some(0), "`vyrn {flag}` exits 0");
        let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert_eq!(
            stdout,
            format!("vyrn {}\n", env!("CARGO_PKG_VERSION")),
            "`vyrn {flag}` prints one line, and it is the crate's version"
        );
    }
}

/// Asking for help is no mistake: it answers on stdout and exits 0, unlike a
/// bare `vyrn`, which prints the same screen to stderr and exits 2.
#[test]
fn help_prints_the_usage_screen_and_exits_zero() {
    let bare = vyrn().output().expect("vyrn");
    assert_eq!(bare.status.code(), Some(2));
    for ask in ["help", "--help", "-h"] {
        let out = vyrn().arg(ask).output().expect("vyrn help");
        assert_eq!(out.status.code(), Some(0), "`vyrn {ask}` exits 0");
        assert_eq!(
            out.stdout, bare.stderr,
            "`vyrn {ask}` prints the usage screen"
        );
    }
}

/// `vyrn help fix`, `vyrn fix --help` and `vyrn fix -h` print one command's
/// part of the usage screen.
#[test]
fn help_for_one_command_prints_its_row() {
    for ask in [["help", "fix"], ["fix", "--help"], ["fix", "-h"]] {
        let out = vyrn().args(ask).output().expect("vyrn help fix");
        assert_eq!(
            out.status.code(),
            Some(0),
            "`vyrn {}` exits 0",
            ask.join(" ")
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "  vyrn fix [file.vyrn]\n      applies the `.copy()` a move diagnostic names, in the file given; every other fix on the menu is a decision and is refused\n",
        );
    }
}

/// `vyrn run` hands its arguments to the program, `--help` among them.
#[test]
fn run_hands_help_to_the_program() {
    let dir = common::scratch("cli-help");
    let file = dir.join("h.vyrn");
    std::fs::write(
        &file,
        "import { args } from \"std/env\"\nimport { print } from \"std/io\"\n\
         fn main() -> Int64 {\n    print(args()[0])\n    return 0\n}\n",
    )
    .expect("write h.vyrn");
    let out = vyrn()
        .arg("run")
        .arg(&file)
        .arg("--help")
        .output()
        .expect("vyrn run");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "--help\n");
}

/// A piped stdout carries the same bytes with the flag as without it. The flag is the
/// CLI's only before the file; after it, `app.vyrn` gets it as an ordinary argument.
#[test]
fn profile_writes_the_table_to_stderr_and_not_to_stdout() {
    let dir = common::scratch("cli-profile");
    let file = dir.join("p.vyrn");
    std::fs::write(
        &file,
        "fn work(n: Int64) -> Int64 {\n\
         \x20   let mut h = 0\n\
         \x20   let mut i = 0\n\
         \x20   while i < n { h = h + i  i = i + 1 }\n\
         \x20   return h\n\
         }\n\
         fn main() -> Int64 {\n\
         \x20   let a = args()\n\
         \x20   print(work(1000) + a.length)\n\
         \x20   return 0\n\
         }\nimport { args } from \"std/env\"\nimport { print } from \"std/io\"\n",
    )
    .unwrap();

    let plain = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let profiled = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg("--profile")
        .arg(&file)
        .output()
        .expect("vyrn run --profile");
    assert!(profiled.status.success());
    assert_eq!(
        plain.stdout, profiled.stdout,
        "the profile changed the program's own output"
    );
    let table = String::from_utf8_lossy(&profiled.stderr).replace("\r\n", "\n");
    assert!(
        table.contains(" operations"),
        "no count on stderr:
{table}"
    );
    assert!(
        String::from_utf8_lossy(&plain.stderr).trim().is_empty(),
        "an unprofiled run printed a table"
    );

    let passed = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .arg("--profile")
        .output()
        .expect("vyrn run file --profile");
    assert!(
        String::from_utf8_lossy(&passed.stderr).trim().is_empty(),
        "a trailing --profile was taken by the CLI"
    );
    // `args()` saw it, so the program's output changed.
    assert_ne!(plain.stdout, passed.stdout);
}

/// The count is wasmtime's fuel, the one column that does not move with the machine.
/// The build phases and `lines read` print only under `VYRN_BUILD_PROFILE`.
#[test]
fn the_compiled_profile_reports_a_repeatable_count_and_no_phases() {
    let dir = common::scratch("cli-profile-wasm");
    let file = dir.join("p.vyrn");
    std::fs::write(
        &file,
        "fn work(n: Int64) -> Int64 {
             let mut h = 0
             let mut i = 0
             while i < n { h = h + i  i = i + 1 }
             return h
         }
         fn main() -> Int64 {
             print(work(1000))
             return 0
         }
import { print } from \"std/io\"\n",
    )
    .unwrap();
    let one = || {
        Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .arg("run")
            .arg("--profile")
            .arg(&file)
            .output()
            .expect("vyrn run --profile")
    };
    let plain = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let first = one();
    assert!(first.status.success());
    assert_eq!(
        plain.stdout, first.stdout,
        "the profile changed the program's own output"
    );
    assert!(
        String::from_utf8_lossy(&plain.stderr).trim().is_empty(),
        "an unprofiled compiled run printed a table"
    );
    let table = String::from_utf8_lossy(&first.stderr).replace(
        "
", "
",
    );
    for row in ["phase", "lines read"] {
        assert!(
            !table.contains(row),
            "`{row}` is a build profile row:
{table}"
        );
    }
    let build = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .env("VYRN_BUILD_PROFILE", "1")
        .arg("run")
        .arg("--profile")
        .arg(&file)
        .output()
        .expect("VYRN_BUILD_PROFILE=1 vyrn run --profile");
    let build = String::from_utf8_lossy(&build.stderr);
    for row in [
        "phase",
        "load",
        "compile",
        "translate",
        "instantiate",
        "run",
    ] {
        assert!(
            build.contains(row),
            "`{row}` is missing under VYRN_BUILD_PROFILE:
{build}"
        );
    }
    let count = |text: &str| -> String {
        text.lines()
            .find(|l| l.starts_with("run: "))
            .unwrap_or_else(|| {
                panic!(
                    "no count:
{text}"
                )
            })
            .to_string()
    };
    let second = one();
    assert_eq!(
        count(&table),
        count(&String::from_utf8_lossy(&second.stderr).replace(
            "
", "
"
        )),
        "fuel is a count, so two runs of one program must report the same one"
    );
}

/// The profile counts every block at the line of the row that made it, and a call into `std`
/// counts at the calling line. The totals are the fixture's own: the instrument is the audit
/// plus a counter, so each block made is freed and none is live at exit.
#[test]
fn the_profile_counts_blocks_per_line() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = vyrn()
        .current_dir(&root)
        .args(["run", "--profile", "examples/knucleotide.vyrn"])
        .stdin(std::fs::File::open(root.join("examples/knucleotide.stdin")).unwrap())
        .output()
        .expect("vyrn run --profile");
    assert!(out.status.success());
    let table = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    assert!(
        table.contains(
            "1,094 blocks; 1,402,088 bytes; 1,094 freed; peak live bytes 337,960; live blocks at exit 0"
        ),
        "{table}"
    );
    let tally = common::line_of(&root.join("examples/knucleotide.vyrn"), "tally(");
    for row in [
        &format!("examples/knucleotide.vyrn:{tally}  countKmers  ") as &str,
        "`tally(..)` may allocate",
        "allocates in `String.toUpper(..)` from std/strings",
    ] {
        assert!(table.contains(row), "no `{row}`:\n{table}");
    }
}

/// `x.m()` is a protocol's method and `m(x)` the function of that name: at a
/// built-in type as at a declared one, and in a generic through its bound. It
/// is no example, since the compiler it is compared with ran the function.
#[test]
fn a_method_call_runs_no_function_of_its_name() {
    let dir = common::scratch("method-beside-function");
    let src = dir.join("beside.vyrn");
    let text = r#"
import { print } from "std/io"

fn size(v: Array<Int64>) -> Int64 { return 100 }
fn mul(a: Int64, b: Int64) -> Int64 { return 7 }

fn steps<T: Iterate>(v: T) -> Int64 { return v.size() }
fn product<T: Mul>(a: T, b: T) -> T { return a.mul(b) }

fn main() -> Int64 {
    let xs: Array<Int64> = [1, 2, 3]
    print("\{steps(xs)} \{xs.size()} \{size(xs)}")
    let n = 3
    print("\{product(n, 4)} \{n.mul(4)} \{mul(n, 4)}")
    return 0
}
"#;
    std::fs::write(&src, text).unwrap();
    let out = common::vyrn()
        .arg("run")
        .arg(&src)
        .output()
        .expect("run vyrn");
    assert!(out.status.success(), "the program failed: {out:?}");
    assert_eq!(common::norm(&out.stdout), "3 3 100\n12 12 7\n");
}

/// `check --json` prints one array on stdout and nothing on stderr: every diagnostic
/// with its rule and its edits, and an empty array for a program with none.
#[test]
fn check_json_prints_every_diagnostic_as_one_array() {
    use vyrn_frontend::schema::{parse_json, Json};
    let dir = common::scratch("check-json");
    let check = |name: &str, source: &str| {
        std::fs::write(dir.join(name), source).expect("write the program");
        let args = ["check", name, "--json"];
        let out = (vyrn().args(args).current_dir(&*dir).output()).expect("vyrn check --json");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "", "{name}: stderr");
        let text = String::from_utf8(out.stdout).expect("UTF-8");
        let Json::Arr(rows) = parse_json(&text).expect("one JSON document") else {
            panic!("an array:\n{text}")
        };
        (out.status.code(), rows)
    };
    let text = |row: &Json, key: &str| match row.get(key) {
        Some(Json::Str(s)) => s.clone(),
        other => panic!("`{key}` is a string: {other:?}"),
    };
    let number = |row: &Json, key: &str| match row.get(key) {
        Some(Json::Num(n)) => *n,
        other => panic!("`{key}` is a number: {other:?}"),
    };

    let (code, rows) = check("good.vyrn", "fn main() -> Int64 { return 0 }\n");
    assert_eq!((code, rows.len()), (Some(0), 0));

    let two = "fn main() -> Int64 {\n    let a: Int64 = \"a\"\n    return missing\n}\n";
    let (code, rows) = check("bad.vyrn", two);
    assert_eq!(code, Some(1));
    let lines: Vec<f64> = rows.iter().map(|r| number(r, "line")).collect();
    assert_eq!(lines, [2.0, 3.0]);
    for r in &rows {
        assert_eq!(
            (text(r, "file").as_str(), text(r, "severity").as_str()),
            ("bad.vyrn", "error")
        );
        assert!(!text(r, "rule").is_empty() && !text(r, "message").is_empty());
    }

    let moved = "type Person = { name: String }\n\
        fn names(ps: read Array<Person>) -> Array<String> {\n\
            let mut out: Array<String> = []\n\
            for p in ps {\n\
                out.push(p.name)\n\
            }\n\
            return out\n\
        }\n\
        fn main() -> Int64 { return names([]).length }\n";
    let (code, rows) = check("moved.vyrn", moved);
    assert_eq!(code, Some(1));
    let Some(Json::Arr(edits)) = rows[0].get("edits") else {
        panic!("`edits` is an array")
    };
    assert_eq!(text(&edits[0], "insert"), ".copy()");
    let Some(Json::Arr(fixes)) = rows[0].get("fixes") else {
        panic!("`fixes` is an array")
    };
    assert!(!fixes.is_empty() && !text(&rows[0], "message").contains("fix:"));
}

/// `vyrn test` solves for no proof: that takes longer than the checks it would
/// remove. `vyrn run` of the same file does.
#[test]
fn a_test_run_proves_no_check_away() {
    let dir = common::scratch("test-keeps-checks");
    let file = dir.join("a.vyrn");
    let text = "fn at(a: Array<Int64>, i: Int64) -> Int64 {\n    return a[i % 2]\n}\n\n\
                fn main() -> Int64 {\n    return at([0, 1], 2)\n}\n\n\
                test \"reads\" {\n    assert(at([0, 1], 1) == 1)\n}\n";
    std::fs::write(&file, text).expect("write a.vyrn");
    let solves = |command: &str| {
        let out = (vyrn().arg(command).arg(&file))
            .env("VYRN_BUILD_PROFILE", "1")
            .output()
            .expect("run vyrn");
        assert!(
            out.status.success(),
            "{command}: {}",
            common::norm(&out.stderr)
        );
        common::norm(&out.stderr).contains("elide: summaries")
    };
    assert_eq!((solves("run"), solves("test")), (true, false));
}

/// A build through clang asks it for its version once: each question is a process.
#[cfg(unix)]
#[test]
fn a_native_build_asks_clang_for_its_version_once() {
    use std::os::unix::fs::PermissionsExt;
    let found = vyrn_codegen::toolchain::find_clang();
    let Some(clang) = common::require_tools("clang", "CLANG", found) else {
        return;
    };
    let dir = common::scratch("clang-asked-once");
    let (file, log, asks) = (dir.join("a.vyrn"), dir.join("log"), dir.join("clang"));
    std::fs::write(&file, "fn main() -> Int64 {\n    return 0\n}\n").expect("write a.vyrn");
    let script = format!(
        "#!/bin/sh\n[ \"$1\" = --version ] && echo asked >> '{}'\nexec '{}' \"$@\"\n",
        log.display(),
        clang.display()
    );
    std::fs::write(&asks, script).expect("write clang");
    std::fs::set_permissions(&asks, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let out = (vyrn()
        .args(["build", "--clang"])
        .arg(&file)
        .arg("-o")
        .arg(dir.join("a")))
    .env("CLANG", &asks)
    .output()
    .expect("run vyrn build");
    assert!(out.status.success(), "{}", common::norm(&out.stderr));
    assert_eq!(std::fs::read_to_string(&log).expect("read log"), "asked\n");
}
