//! Tests `vyrn test`: exact stdout, exit codes, the `--name` filter,
//! the no-tests case, test bodies stripped from emitted code, and a project's
//! modules each run as their own root.

use std::process::Command;

use crate::common;
use common::scratch;

fn vyrn() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vyrn"))
}

fn norm(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

#[test]
fn runs_passing_and_failing_tests_with_exact_output() {
    let dir = scratch("mixed");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"one plus one\" {\n\
         \x20   assertEq(1 + 1, 2)\n\
         }\n\
         test \"prints then fails\" {\n\
         \x20   print(7)\n\
         \x20   assert(1 == 2)\n\
         }\n\
         test \"mismatch message\" {\n\
         \x20   assertEq(3 + 4, 8)\n\
         }\nimport { print } from \"std/io\"\nimport { assert, assertEq } from \"std/assert\"\n",
    )
    .unwrap();
    let out = vyrn().arg("test").arg(&file).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stdout = norm(&out.stdout);
    let expected = "test \"one plus one\" ... ok\n\
                    7\n\
                    test \"prints then fails\" ... FAILED: assertion failed at line 6\n\
                    test \"mismatch message\" ... FAILED: assertion failed at line 9: 7 != 8\n\
                    \n\
                    1 passed, 2 failed\n";
    assert_eq!(stdout, expected, "got:\n{stdout}");
}

#[test]
fn all_passing_exits_zero() {
    let dir = scratch("allpass");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"a\" { assert(true) }\ntest \"b\" { assertEq(2, 2) }\nimport { assert, assertEq } from \"std/assert\"\n",
    )
    .unwrap();
    let out = vyrn().arg("test").arg(&file).output().unwrap();
    assert!(out.status.success());
    let stdout = norm(&out.stdout);
    assert_eq!(
        stdout, "test \"a\" ... ok\ntest \"b\" ... ok\n\n2 passed, 0 failed\n",
        "got:\n{stdout}"
    );
}

#[test]
fn name_filter_selects_a_subset() {
    let dir = scratch("filter");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"alpha\" { assert(true) }\n\
         test \"beta\" { assert(true) }\n\
         test \"alphabet\" { assert(true) }\nimport { assert } from \"std/assert\"\n",
    )
    .unwrap();
    let out = vyrn()
        .arg("test")
        .arg(&file)
        .args(["--name", "alpha"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let stdout = norm(&out.stdout);
    assert_eq!(
        stdout, "test \"alpha\" ... ok\ntest \"alphabet\" ... ok\n\n2 passed, 0 failed\n",
        "got:\n{stdout}"
    );
}

#[test]
fn a_name_filter_that_selects_nothing_prints_no_tests() {
    let dir = scratch("filter-none");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"a\" { assert(true) }\nimport { assert } from \"std/assert\"\n",
    )
    .unwrap();
    let out = vyrn()
        .arg("test")
        .arg(&file)
        .args(["--name", "z"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(norm(&out.stdout), "no tests\n");
}

#[test]
fn no_tests_prints_no_tests_and_exits_zero() {
    let dir = scratch("none");
    let file = dir.join("t.vyrn");
    std::fs::write(&file, "fn main() -> Int64 { return 0 }\n").unwrap();
    let out = vyrn().arg("test").arg(&file).output().unwrap();
    assert!(out.status.success());
    assert_eq!(norm(&out.stdout), "no tests\n");
}

#[test]
fn a_file_may_have_both_tests_and_a_main() {
    let dir = scratch("both");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"t\" { assertEq(6 * 7, 42) }\n\
         fn main() -> Int64 { print(99) return 0 }\nimport { print } from \"std/io\"\nimport { assertEq } from \"std/assert\"\n",
    )
    .unwrap();
    let run = vyrn().arg("run").arg(&file).output().unwrap();
    assert!(run.status.success());
    assert_eq!(norm(&run.stdout).trim(), "99");
    let test = vyrn().arg("test").arg(&file).output().unwrap();
    assert!(test.status.success());
    assert_eq!(
        norm(&test.stdout),
        "test \"t\" ... ok\n\n1 passed, 0 failed\n"
    );
}

#[test]
fn test_bodies_are_stripped_from_emitted_ir() {
    let dir = scratch("strip");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "test \"UNIQUE_TEST_MARKER\" { let s = \"SECRET_IN_TEST_BODY\" print(s.byteLength) }\n\
         fn main() -> Int64 { print(1) return 0 }\nimport { print } from \"std/io\"\n",
    )
    .unwrap();
    let out = vyrn().arg("emit-wat").arg(&file).output().unwrap();
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let ir = norm(&out.stdout);
    assert!(
        !ir.contains("SECRET_IN_TEST_BODY"),
        "test string leaked into IR"
    );
    assert!(
        !ir.contains("UNIQUE_TEST_MARKER"),
        "test name leaked into IR"
    );
}

/// An importer neither parses nor checks the imported module's tests; `vyrn
/// test` with no file runs that module as its own root and reports it.
#[test]
fn an_imported_modules_tests_belong_to_that_module() {
    let dir = scratch("project");
    std::fs::write(dir.join("vyrn.json"), "{}\n").unwrap();
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn two() -> Int64 { return 2 }\n\
         test \"ill-typed\" { let x: Int64 = \"two\" }\n",
    )
    .unwrap();
    let main = dir.join("main.vyrn");
    std::fs::write(
        &main,
        "import { two } from \"./lib\"\n\
         fn main() -> Int64 { return two() }\n\
         test \"two\" { assertEq(two(), 2) }\nimport { assertEq } from \"std/assert\"\n",
    )
    .unwrap();

    let check = vyrn().arg("check").arg(&main).output().unwrap();
    assert!(check.status.success(), "{}", norm(&check.stderr));

    let all = vyrn().arg("test").current_dir(&dir).output().unwrap();
    assert_eq!(all.status.code(), Some(1));
    assert_eq!(
        norm(&all.stdout),
        "lib.vyrn\n\nmain.vyrn\ntest \"two\" ... ok\n\n1 passed, 0 failed\n\n2 modules, 1 failed\n"
    );
    assert!(norm(&all.stderr).contains("`x` declared Int64 but initializer is String"));

    let one = vyrn().arg("test").arg(&main).output().unwrap();
    assert!(one.status.success(), "{}", norm(&one.stderr));
}

/// A `gen fn` helper that calls a `gen fn` has no runtime lowering, so it is
/// skipped rather than failing every importer's build (`std/vyx/hints`'s
/// `fires`).
#[test]
fn a_gen_fn_that_calls_a_generator_does_not_fail_the_build() {
    let dir = scratch("gen-caller");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        "gen fn quoted(s: String) -> String {
             return s + \"!\"
         }
         gen fn onlyTestsCallThis() -> String {
             return quoted(\"x\")
         }
         fn main() -> Int64 {
             print(\"ok\")
             return 0
         }
import { print } from \"std/io\"
",
    )
    .unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    assert!(
        out.status.success()
            && norm(&out.stdout)
                == "ok
",
        "{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );

    // A plain helper's call to a `gen fn` refuses at that call.
    let file = dir.join("u.vyrn");
    std::fs::write(
        &file,
        "gen fn quoted(s: String) -> String {
             return s + \"!\"
         }
         fn viaHelper() -> String {
             return quoted(\"x\")
         }
         fn main() -> Int64 {
             print(viaHelper())
             return 0
         }
import { print } from \"std/io\"
",
    )
    .unwrap();
    let out = vyrn().arg("run").arg(&file).output().expect("vyrn run");
    let said = norm(&out.stderr);
    assert!(
        !out.status.success() && said.contains(":5:21: `quoted` is a `gen fn`"),
        "{said}"
    );
}

/// Only the root's `main` is the entry point: a module with a `main` can be
/// imported by a file under test, and is not what a root without one runs.
#[test]
fn an_imported_main_is_not_the_programs() {
    let dir = scratch("importedmain");
    std::fs::write(
        dir.join("lib.vyrn"),
        "export fn two() -> Int64 { return 2 }\n\
         fn main() -> Int64 { print(\"lib\") return 0 }\n\
         import { print } from \"std/io\"\n",
    )
    .unwrap();
    let root = dir.join("root.vyrn");
    std::fs::write(
        &root,
        "import { two } from \"./lib\"\nimport { assertEq } from \"std/assert\"\n\
         test \"two\" { assertEq(two(), 2) }\n",
    )
    .unwrap();
    let tested = vyrn().arg("test").arg(&root).output().unwrap();
    assert_eq!(
        norm(&tested.stdout),
        "test \"two\" ... ok\n\n1 passed, 0 failed\n"
    );
    let run = vyrn().arg("run").arg(&root).output().unwrap();
    assert!(!run.status.success());
    assert_eq!(norm(&run.stdout), "");
}

/// Runs `vyrn test` with `args` over `source` and returns its exit code and output.
fn tested(name: &str, source: &str, args: &[&str]) -> (Option<i32>, String) {
    let dir = scratch(name);
    let file = dir.join("t.vyrn");
    std::fs::write(&file, source).unwrap();
    let out = vyrn().arg("test").arg(&file).args(args).output().unwrap();
    let said = norm(&out.stdout) + &norm(&out.stderr);
    (out.status.code(), said)
}

#[test]
fn a_passing_tests_output_prints_before_its_line() {
    let (_, said) = tested(
        "output",
        "import { print } from \"std/io\"\ntest \"a\" { print(1) }\ntest \"b\" { print(2) }\n",
        &[],
    );
    assert_eq!(
        said,
        "1\ntest \"a\" ... ok\n2\ntest \"b\" ... ok\n\n2 passed, 0 failed\n"
    );
}

const HOOKS: &str = r#"import { AfterAll, AfterEach, BeforeAll, BeforeEach } from "std/test"
import { assert } from "std/assert"
import { print } from "std/io"

@BeforeAll
test "open" { print("open") }
@BeforeEach
test "in" { print("in") }
@AfterEach
test "out" { print("out") }
@AfterAll
test "close" { print("close") }

test "a" { print("a") }
test "b" { assert(false) }
"#;

#[test]
fn hooks_run_around_each_test_that_runs_failed_or_not() {
    let (code, said) = tested("hooks", HOOKS, &[]);
    assert_eq!(code, Some(1));
    assert_eq!(
        said,
        "open\nin\na\nout\ntest \"a\" ... ok\nin\nout\n\
         test \"b\" ... FAILED: assertion failed at line 15\nclose\n\n1 passed, 1 failed\n"
    );
    let (_, said) = tested("hooks-filter", HOOKS, &["--name", "nothing"]);
    assert_eq!(said, "no tests\n");
}

#[test]
fn a_failed_hook_fails_what_it_ran_for_and_is_named() {
    let each = HOOKS.replace("print(\"in\")", "assert(1 == 2)");
    let (_, said) = tested("hook-each", &each, &["--name", "a"]);
    assert!(
        said.contains("test \"a\" ... FAILED: before each \"in\": assertion failed at line 8"),
        "{said}"
    );
    let all = HOOKS.replace("print(\"open\")", "assert(1 == 2)");
    let (code, said) = tested("hook-all", &all, &[]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("before all \"open\" ... FAILED: ")
            && said.contains("test \"a\" ... skipped: before all \"open\": "),
        "{said}"
    );
}

// A hook left out does not run and says so; a mark no hook can follow is refused.
#[test]
fn a_mark_on_a_hook_is_followed_or_refused() {
    let hook = |mark: &str| {
        HOOKS
            .replace(
                "import { AfterAll",
                "import { Fails, Only, Repeat, Retry, Skip, Todo, AfterAll",
            )
            .replace("@BeforeEach\n", &format!("@BeforeEach {mark}\n"))
    };
    let (_, said) = tested(
        "hook-skip",
        &hook("@Skip { reason: \"no\" }"),
        &["--name", "a"],
    );
    assert_eq!(
        said,
        "before each \"in\" ... skipped: no\nopen\na\nout\ntest \"a\" ... ok\nclose\n\n\
         1 passed, 0 failed, 1 skipped\n"
    );
    let (_, said) = tested("hook-todo", &hook("@Todo"), &["--name", "a"]);
    assert!(
        said.contains("before each \"in\" ... todo\nopen\na\nout\n"),
        "{said}"
    );
    for (mark, part) in [
        ("@Only", "only"),
        ("@Fails", "fails"),
        ("@Retry { times: 2 }", "attempts"),
        ("@Repeat { times: 2 }", "runs"),
    ] {
        let (code, said) = tested("hook-refused", &hook(mark), &[]);
        assert_eq!(code, Some(1));
        let why = format!(
            ": the marks of \"in\": a hook runs before each, so its plan may set `skip`, \
             `todo` and `timeout`, not `{part}`"
        );
        assert!(said.contains(&why), "{said}");
    }
}

const MARKS: &str = r#"import { Fails, Repeat, Retry, Skip, SkipIf, TestMark, TestPlan, Todo } from "std/test"
import { assert, assertEq } from "std/assert"

let mut tries = 0

type Planet = { name: String }

impl TestMark for Planet {
    fn mark(self, plan: modify TestPlan) {
        if self.name != "mars" {
            plan.skip = Some("this is \{self.name}")
        }
    }
}

@Retry { times: 3 }
test "flaky" {
    tries += 1
    assertEq(tries, 3)
}
@Repeat { times: 2 }
test "steady" { assert(true) }
@Skip { reason: "no" }
test "skipped" { assert(false) }
@SkipIf { when: 1 == 2, reason: "never" }
test "runs" { assert(true) }
@Todo
test "later" { assert(false) }
@Fails
test "known" { assert(false) }
@Fails
test "fixed" { assert(true) }
@Planet { name: "earth" }
test "mars" { assert(false) }
"#;

#[test]
fn a_mark_changes_how_its_test_runs() {
    let (code, said) = tested("marks", MARKS, &[]);
    assert_eq!(code, Some(1));
    assert_eq!(
        said,
        "test \"flaky\" ... ok (3 runs)\n\
         test \"steady\" ... ok (2 runs)\n\
         test \"skipped\" ... skipped: no\n\
         test \"runs\" ... ok\n\
         test \"later\" ... todo\n\
         test \"known\" ... ok\n\
         test \"fixed\" ... FAILED: it passed, and @Fails says it must not\n\
         test \"mars\" ... skipped: this is earth\n\n\
         4 passed, 1 failed, 2 skipped, 1 todo\n"
    );
}

#[test]
fn only_leaves_the_other_tests_out() {
    let (_, said) = tested(
        "only",
        "import { Only } from \"std/test\"\ntest \"a\" {}\n@Only\ntest \"b\" {}\n",
        &[],
    );
    assert_eq!(
        said,
        "test \"b\" ... ok\n\n1 passed, 0 failed, 1 left out by @Only\n"
    );
}

#[test]
fn a_value_that_is_no_mark_is_refused_at_its_test() {
    let (code, said) = tested("no-mark", "type Plain = {}\n@Plain\ntest \"a\" {}\n", &[]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("t.vyrn:2:") && said.contains("TestMark"),
        "{said}"
    );
}

#[test]
fn a_run_past_its_limit_fails_and_the_next_test_runs() {
    let (code, said) = tested(
        "timeout",
        r#"import { Duration } from "std/time/duration"
import { Timeout } from "std/test"
@Timeout { limit: Duration.millis(50) }
test "spins" {
    let mut i = 0
    while i >= 0 { i = i + 1 - 1 }
}
test "b" {}
"#,
        &["--timeout", "60000"],
    );
    assert_eq!(code, Some(1));
    assert_eq!(
        said,
        "test \"spins\" ... FAILED: timed out after 50 ms\ntest \"b\" ... ok\n\n\
         1 passed, 1 failed\n"
    );
}

const THREE: &str = "import { assert } from \"std/assert\"\ntest \"a\" {}\n\
                     test \"b\" { assert(false) }\ntest \"c\" { assert(false) }\n";

#[test]
fn bail_starts_no_test_after_that_many_failures() {
    let (_, said) = tested("bail", THREE, &["--bail", "1"]);
    assert!(said.ends_with("\n1 passed, 1 failed\n"), "{said}");
}

#[test]
fn a_seed_repeats_an_order() {
    let many: String = (0..20).map(|k| format!("test \"t{k}\" {{}}\n")).collect();
    let (_, one) = tested("seed-1", &many, &["--seed", "7"]);
    let (_, two) = tested("seed-2", &many, &["--seed", "7"]);
    let (_, plain) = tested("seed-3", &many, &[]);
    assert_eq!(one, two);
    assert_ne!(one.lines().next(), plain.lines().next());
    assert!(
        one.ends_with("shuffled: --seed 7 repeats this order\n"),
        "{one}"
    );
}

#[test]
fn each_reporter_tells_the_same_run() {
    let (_, dots) = tested("dots", THREE, &["--reporter", "dots"]);
    assert!(dots.starts_with(".FF\ntest \"b\" ... FAILED: "), "{dots}");
    let (_, junit) = tested("junit", THREE, &["--reporter", "junit"]);
    assert!(
        junit.contains("tests=\"3\" failures=\"2\" errors=\"0\" skipped=\"0\"")
            && junit.contains("line=\"3\"")
            && junit.contains("<failure message=\"assertion failed at line 3\"/>"),
        "{junit}"
    );
    let (_, github) = tested("github", THREE, &["--reporter", "github"]);
    assert!(
        github.contains(",line=3,title=b::assertion failed at line 3\n"),
        "{github}"
    );
    let (code, said) = tested("no-reporter", THREE, &["--reporter", "loud"]);
    assert_eq!(code, Some(2));
    assert!(said.contains("takes one of list, failures, dots, json, junit, github, lcov"));
}

#[test]
fn a_directory_runs_each_file_and_a_document_covers_them_all() {
    let dir = scratch("dir");
    std::fs::write(dir.join("a.vyrn"), "test \"a\" {}\n").unwrap();
    std::fs::write(dir.join("b.vyrn"), THREE).unwrap();
    std::fs::write(dir.join("c.vyrn"), "test \"c\" { nothing() }\n").unwrap();
    std::fs::write(dir.join("none.vyrn"), "fn f() {}\n").unwrap();
    let xml = dir.join("out.xml");
    let run = |more: &[&str]| {
        let out = vyrn().arg("test").arg(&dir).args(more).output().unwrap();
        (out.status.code(), norm(&out.stdout))
    };
    let (code, said) = run(&["--reporter", &format!("junit={}", xml.display())]);
    assert_eq!(code, Some(1));
    assert!(
        said.starts_with("a.vyrn\ntest \"a\" ... ok\n\n1 passed, 0 failed\n\nb.vyrn\n")
            && said.ends_with("\n3 modules, 2 failed\n"),
        "{said}"
    );
    let xml = std::fs::read_to_string(xml).unwrap();
    let (_, said) = run(&["--reporter", "junit"]);
    assert!(said.starts_with("<?xml"), "{said}");
    assert!(
        xml.matches("<testsuite ").count() == 3 && xml.contains("<error message="),
        "{xml}"
    );
    let shards: Vec<String> = (1..=3)
        .map(|k| run(&["--shard", &format!("{k}/3")]).1)
        .collect();
    for (k, file) in ["a.vyrn", "b.vyrn", "c.vyrn"].iter().enumerate() {
        assert!(shards[k].starts_with(file), "{}", shards[k]);
    }
}

#[test]
fn a_snapshot_is_written_once_compared_and_updated() {
    let dir = scratch("snapshots");
    let kept = dir.join("snapshots/t/menu/open.txt");
    let run = |text: &str, ci: &str, more: &[&str]| {
        let source = format!(
            "import {{ assertSnapshot }} from \"std/test/snapshot\"\ntest \"menu\" {{\n    \
             assertSnapshot(\"menu/open.txt\", {text:?})\n}}\n"
        );
        std::fs::write(dir.join("t.vyrn"), source).unwrap();
        let mut c = vyrn();
        c.current_dir(&*dir).env("CI", ci).args(["test", "t.vyrn"]);
        let out = c.args(more).output().unwrap();
        (out.status.code(), norm(&out.stdout) + &norm(&out.stderr))
    };
    let (code, said) = run("a\nb\n", "true", &[]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("line 3: there is no snapshot snapshots/t/menu/open.txt."),
        "{said}"
    );
    assert!(!kept.exists());
    let (code, said) = run("a\nb\n", "", &[]);
    assert_eq!(code, Some(0), "{said}");
    assert!(
        said.ends_with("1 snapshot written in snapshots/t\n"),
        "{said}"
    );
    std::fs::write(&kept, "a\r\nb\r\n").unwrap();
    let (code, said) = run("a\nb\n", "true", &[]);
    assert_eq!(code, Some(0), "{said}");
    let (code, said) = run("a\nB\n", "", &[]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("differs:\n  line 2:\n  - b\n  + B\n"),
        "{said}"
    );
    let old = dir.join("snapshots/t/old.txt");
    std::fs::write(&old, "x").unwrap();
    let (code, said) = run("a\nb\n", "", &[]);
    assert_eq!(code, Some(0));
    assert!(
        said.contains("no test reads, which --update removes: snapshots/t/old.txt"),
        "{said}"
    );
    let (code, said) = run("a\nB\n", "", &["--name", "menu", "--update"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(old.exists(), "a filtered run removes nothing");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "a\nB\n");
    let (_, said) = run("a\nB\n", "", &["--update"]);
    assert!(
        said.contains("1 snapshot removed: snapshots/t/old.txt"),
        "{said}"
    );
    assert!(!old.exists());
}

#[test]
fn two_texts_under_one_snapshot_name_fail() {
    let dir = scratch("snapshots-shared");
    let source = "import { assertSnapshot } from \"std/test/snapshot\"\n\
         test \"one\" {\n    assertSnapshot(\"same.txt\", \"a\")\n}\n\
         test \"two\" {\n    assertSnapshot(\"Same.txt\", \"b\")\n}\n";
    std::fs::write(dir.join("t.vyrn"), source).unwrap();
    let mut c = vyrn();
    c.current_dir(&*dir).env("CI", "");
    let out = c.args(["test", "t.vyrn", "--update"]).output().unwrap();
    let said = norm(&out.stdout) + &norm(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("1 passed, 1 failed"), "{said}");
}

#[test]
fn coverage_adds_up_the_files_and_counts_what_no_test_loads() {
    let dir = scratch("coverage");
    let lib = "export fn sign(n: Int64) -> String {\n    if n < 0 {\n        return \"-\"\n    \
               }\n    return \"+\"\n}\n\nexport fn same<T>(x: consume T) -> T {\n    return x\n}\n";
    let test = |n: &str| {
        format!(
            "import {{ sign }} from \"./lib\"\nimport {{ assert }} from \"std/assert\"\n\
             type Said = {{ it: String }}\n\n\
             test \"t\" {{\n    assert(toJson(Said {{ it: sign({n}) }}) != \"\")\n}}\n"
        )
    };
    std::fs::write(dir.join("lib.vyrn"), lib).unwrap();
    std::fs::write(dir.join("a.vyrn"), test("1")).unwrap();
    std::fs::write(dir.join("b.vyrn"), test("2")).unwrap();
    std::fs::write(
        dir.join("unused.vyrn"),
        "fn f() -> Int64 {\n    return 1\n}\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let mut c = vyrn();
        let out = c.current_dir(&*dir).arg("test").args(args).output();
        let out = out.unwrap();
        (out.status.code(), norm(&out.stdout) + &norm(&out.stderr))
    };
    let (code, said) = run(&[".", "--coverage", "--reporter", "lcov=out.info"]);
    assert_eq!(code, Some(0), "{said}");
    assert!(
        said.ends_with(
            "\nfile         % functions  % lines  lines not run\n\
             lib.vyrn            50.0     50.0  3,9\n\
             unused.vyrn          0.0      0.0  2\n\
             all files           33.3     40.0\n"
        ),
        "{said}"
    );
    let info = std::fs::read_to_string(dir.join("out.info")).unwrap();
    assert!(
        info.contains(
            "SF:lib.vyrn\nFN:1,sign\nFN:8,same\nFNDA:2,sign\nFNDA:0,same\nFNF:2\nFNH:1\n\
             DA:2,2\nDA:3,0\nDA:5,2\nDA:9,0\nLF:4\nLH:2\nend_of_record\n"
        ),
        "{info}"
    );
    assert_eq!(run(&["a.vyrn", "--min-coverage", "50"]).0, Some(0));
    let (code, said) = run(&["a.vyrn", "--min-coverage", "51"]);
    assert_eq!(code, Some(1));
    assert!(
        said.contains("50.0% of the lines ran, under --min-coverage 51"),
        "{said}"
    );
}

/// A module of functions to mock, and tests of it.
const MOCKED: &str = r#"import { calls, mock } from "std/test"
import { assertEq } from "std/assert"
import { readFile } from "std/files"
import { Duration } from "std/time/duration"
import { sleep } from "std/task"
import { now } from "std/time"

type Users = { shard: Int64 }

impl Users {
    fn find(self, id: Int64) -> String {
        return "user \{id}"
    }
}

fn send(to: consume String, text: String) -> Option<Int64> {
    return None
}

fn signUp(name: String) -> Int64 {
    return send(name.copy(), "hello \{name}") ?? 0
}

fn half(n: Int64) -> Int64 where value <= n || n < 0 {
    return n / 2
}

fn slow(n: Int64) -> Int64 {
    await sleep(Duration.seconds(1))
    return n
}

fn after(n: Int64) -> Int64 {
    return await slow(n) + 1
}

fn config() -> String {
    return match readFile("/nope") {
        Ok(text) => text,
        Err(_) => "none",
    }
}

fn next(n: Int64) -> Int64 {
    return n + 1
}

fn age() -> Int64 {
    return now() - 40
}

fn found() -> String {
    return Users { shard: 1 }.find(3)
}

test "a mock answers every caller" {
    let code = 7
    mock(send, (to, text) -> Some(code))
    assertEq(signUp("ann"), 7)
    assertEq(calls(send).length, 1)
    assertEq(calls(send)[0].1, "hello ann")
}

test "it ends with its test" {
    assertEq(calls(send).length, 0)
    assertEq(signUp("ann"), 0)
    assertEq(calls(send)[0].0, "ann")
}

test "std, the host, a method and a function that waits" {
    mock(now, () -> 2)
    assertEq(age(), -38)
    assertEq(calls(now).length, 1)
    mock(readFile, path -> Ok("text of \{path}"))
    assertEq(config(), "text of /nope")
    mock(Users.find, (users, id) -> "\{users.shard}:\{id}")
    assertEq(found(), "1:3")
    mock(slow, n -> n * 10)
    assertEq(await after(2), 21)
}

test "a mock keeps its function's promise" {
    mock(half, next)
    assertEq(half(2), 3)
}
"#;

// A hook around the tests meets no mock and no call of the last one, and a mock it sets
// ends with it.
#[test]
fn a_mock_ends_before_a_hook_after_all_runs() {
    let src = r#"import { AfterAll, BeforeAll, calls, mock } from "std/test"
import { assertEq } from "std/assert"

fn next(n: Int64) -> Int64 {
    return n + 1
}

@BeforeAll
test "open" { mock(next, n -> 5) }
@BeforeAll
test "warm" { assertEq(next(1), 2) }
@AfterAll
test "close" {
    assertEq(next(1), 2)
    assertEq(calls(next).length, 1)
    mock(next, n -> 7)
}
@AfterAll
test "leave" { assertEq(next(1), 2) }

test "a" {
    mock(next, n -> 9)
    assertEq(next(1), 9)
}
"#;
    let (code, said) = tested("mock-hooks", src, &[]);
    assert_eq!(said, "test \"a\" ... ok\n\n1 passed, 0 failed\n");
    assert_eq!(code, Some(0));
}

#[test]
fn a_mock_stands_for_its_function_until_its_test_ends() {
    let dir = scratch("mock-check");
    std::fs::write(dir.join("t.vyrn"), MOCKED).unwrap();
    let out = vyrn()
        .arg("check")
        .arg(dir.join("t.vyrn"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let (code, said) = tested("mock", MOCKED, &[]);
    assert_eq!(code, Some(1));
    assert_eq!(
        said,
        "test \"a mock answers every caller\" ... ok\n\
         test \"it ends with its test\" ... ok\n\
         test \"std, the host, a method and a function that waits\" ... ok\n\
         test \"a mock keeps its function's promise\" ... \
         FAILED: validation failed for the result of `half`\n\n3 passed, 1 failed\n"
    );
}

const SCREEN: &str = r##"import { clickOn, countAll, showView, textOf, typeInto, valueOf } from "std/test/views"
import { el, text, attr, cls, on, Html } from "std/html"
import { onInput, onPlain } from "std/html/events"
import { assertEq } from "std/assert"

let mut tasks: Array<String> = []
let mut draft: String = ""

fn write(s: String) {
    draft = s.copy()
}

fn add() {
    tasks.push(draft.copy())
    draft = ""
}

fn view() -> Html {
    let mut rows: Array<Html> = []
    for t in tasks {
        rows.push(el("li", [], [text(t.copy())]))
    }
    return el("div", [], [
        el("input", [attr("name", "title"), attr("value", draft.copy()), on("input", onInput(e -> write(e.value)))], []),
        el("button", [cls("add"), on("click", onPlain(() -> add()))], [text("Add")]),
        el("ul", [], rows),
    ])
}

test "a new task joins the list" {
    showView(view)
    typeInto("input[name=title]", "Milk")
    clickOn("button.add")
    assertEq(countAll("li"), 1)
    assertEq(textOf("li"), "Milk")
    assertEq(valueOf("input"), "")
    clickOn("button.gone")
}
test "nobody types into a list" { typeInto("ul", "x") }
"##;

// A view is shown, clicked and typed into with no browser, and a step that finds no one
// element says so at its line and shows what the view held.
#[test]
fn a_view_is_tested_with_no_browser() {
    let (code, said) = tested("screen", SCREEN, &[]);
    assert_eq!(code, Some(1));
    assert_eq!(
        said,
        "test \"a new task joins the list\" ... FAILED: assertion failed at line 37: `button.gone` \
         finds 0 elements, not one, in:\n  <div><input name=\"title\" value=\"\"><button class=\"add\">\
         Add</button><ul><li>Milk</li></ul></div>\n\
         test \"nobody types into a list\" ... FAILED: assertion failed at line 39: nobody types \
         into `<ul>`\n\n0 passed, 2 failed\n"
    );
}

/// The test build drops `main` and numbers the program again, so each body after it takes
/// the numbers of the one before. The literal of a `schemaOf` stays with its own call.
#[test]
fn a_schema_stays_with_its_call_where_main_is_dropped() {
    let dir = scratch("renumbered");
    let file = dir.join("t.vyrn");
    std::fs::write(
        &file,
        r#"import { assertEq } from "std/assert"

type Port = Int64 where value >= 1

fn main() -> Int64 {
    return 0
}

fn schemaName() -> String {
    let s = schemaOf<Port>()
    return s.name.copy()
}

fn plain() -> String {
    let s = greeting()
    return s
}

fn greeting() -> String {
    return "hello"
}

test "a call keeps its meaning beside a schema" {
    assertEq(schemaName(), "Port")
    assertEq(plain(), "hello")
}
"#,
    )
    .unwrap();
    let out = vyrn().arg("test").arg(&file).output().unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
}

/// Tests that ask for values, and types for them.
const VALUES: &str = r#"
import { assert, assertEq } from "std/assert"
import { print } from "std/io"
import { Cases, Fails } from "std/test"
import { anyBetween, anyOf, anyValue, assume } from "std/test/values"

type Kind = "soft" | "solid"

type Order = { id: Int64 where value > 0, kind: Option<Kind>, tags: Array<String> }

type Span = { from: Int64, to: Int64 } where from <= to

type Word = String where value =~ "[a-z]{2,4}-\\d+"

type Leaf = {}

type Node = { left: Tree, right: Tree, n: UInt8 }

type Tree = Leaf | Node

let mut seen = 0

fn depth(t: Tree) -> Int64 {
    return match t {
        Leaf => 0,
        Node(l, r, _) => 1 + depth(l) + depth(r),
    }
}

test "holds" {
    let order = anyValue<Order>()
    let span = anyValue<Span>()
    let word = anyValue<Word>()
    assert(order.id > 0 && span.from <= span.to && word.byteLength >= 4)
}

test "a field" {
    let order = anyValue<Order>()
    print("ran")
    assertEq(order.tags.length, 0)
}

test "a rule of two fields" {
    let span = anyValue<Span>()
    assert(span.to - span.from < 10)
}

test "a pattern" {
    let word = anyValue<Word>()
    assert(word.byteLength < 6)
}

test "a type in itself" {
    let t = anyValue<Tree>()
    assert(depth(t) < 2)
}

test "two equal elements" {
    let xs = anyValue<Array<UInt8>>()
    for i in 0..xs.length {
        for j in 0..i {
            assert(xs[i] != xs[j])
        }
    }
}

test "a number of the source" {
    let n = anyValue<Int64>()
    assert(n != 123456789)
}

test "a character" {
    let s = anyValue<String>()
    assertEq(s.byteLength, s.chars().length)
}

test "an element past the end" {
    let xs = anyValue<Map<String, (Bool, Float64)>>()
    let i = anyBetween(0, 5)
    assertEq(xs.keys()[i], xs.keys()[i])
}

test "each run starts alike" {
    let n = anyValue<Int64>()
    seen = seen + 1
    assert(seen == 1 && n == n)
}

@Cases { count: 7 }
test "some runs" {
    let n = anyOf([3, 4])
    assert(n > 2)
}

test "never met" {
    let n = anyValue<Int64>()
    assume(n == 77)
}

@Fails
test "fails for one" {
    let n = anyValue<Int64>()
    assert(n < 10)
}

test "asks for none" {
    print("once")
}
"#;

#[test]
fn a_test_that_asks_for_values_fails_with_the_smallest_ones() {
    let (code, said) = tested("values", VALUES, &[]);
    assert_eq!(code, Some(1), "{said}");
    let head = said.split("test \"never met\"").next().unwrap_or_default();
    assert_eq!(
        head,
        r#"test "holds" ... ok (100 runs)
ran
test "a field" ... FAILED: assertion failed at line 40: 1 != 0
    line 38: order = Order { id: 1, kind: None, tags: [""] }
test "a rule of two fields" ... FAILED: assertion failed at line 45
    line 44: span = Span { from: -10, to: 0 }
test "a pattern" ... FAILED: assertion failed at line 50
    line 49: word = "aaaa-0"
test "a type in itself" ... FAILED: assertion failed at line 55
    line 54: t = Node { left: Leaf, right: Node { left: Leaf, right: Leaf, n: 0 }, n: 0 }
test "two equal elements" ... FAILED: assertion failed at line 62
    line 59: xs = [0, 0]
test "a number of the source" ... FAILED: assertion failed at line 69
    line 68: n = 123456789
test "a character" ... FAILED: assertion failed at line 74: 2 != 1
    line 73: s = "\u{80}"
test "an element past the end" ... FAILED: array index 0 out of bounds
    line 78: xs = [:]
    line 79: i = 0
test "each run starts alike" ... ok (100 runs)
test "some runs" ... ok (7 runs)
"#
    );
    assert!(
        said.contains("write a function that builds such values"),
        "{said}"
    );
    assert!(said.contains("test \"fails for one\" ... ok"), "{said}");
    assert!(
        said.contains("once\ntest \"asks for none\" ... ok\n"),
        "{said}"
    );
    assert!(said.ends_with("\n5 passed, 9 failed\n"), "{said}");
}

#[test]
fn a_seed_chooses_the_values_and_no_seed_always_the_same() {
    const ONE: &str = "test \"t\" {\n    let n = anyValue<Int64>()\n    print(\"\\{n}\")\n    assert(n == 1)\n}\n\
        import { print } from \"std/io\"\nimport { assert } from \"std/assert\"\nimport { anyBetween, anyValue } from \"std/test/values\"\n\
        test \"u\" {\n    let n = anyBetween(5, 1000000)\n    print(\"\\{n}\")\n}\n";
    let run = |args: &[&str]| tested(&format!("seeded{}", args.len()), ONE, args).1;
    assert_eq!(run(&[]), run(&[]));
    assert_ne!(run(&[]), run(&["--seed", "5"]));
}

/// Each test hides a fault behind a value that code often forgets, and the values find each.
#[test]
fn a_fault_behind_a_forgotten_value_is_found() {
    const CODE: &str = r#"export fn code(n: Int64) -> Int64 {
    return if n == 70123 { 1 } else { 0 }
}

export fn weight(x: Float64) -> Int64 {
    return if x == 2.718 { 1 } else { 0 }
}
"#;
    const FAULTS: &str = r#"import { assert } from "std/assert"
import { Cases } from "std/test"
import { anyValue } from "std/test/values"
import { code, weight } from "./code"

type Percent = Int64 where value >= 3 && value <= 997

type Name = String where value.byteLength >= 2 && value.byteLength <= 40

@Cases { count: 1000 }
test "the least Int64" {
    assert(anyValue<Int64>() != -9223372036854775808)
}

@Cases { count: 1000 }
test "the greatest Int64" {
    assert(anyValue<Int64>() != 9223372036854775807)
}

@Cases { count: 1000 }
test "the greatest Int32" {
    assert(anyValue<Int32>() != 2147483647)
}

@Cases { count: 1000 }
test "the greatest UInt64" {
    assert(anyValue<UInt64>() + 1 != 0)
}

@Cases { count: 1000 }
test "minus one" {
    assert(anyValue<Int64>() != -1)
}

@Cases { count: 1000 }
test "past 32 bits" {
    assert(anyValue<Int64>() != 4294967296)
}

@Cases { count: 1000 }
test "a sum one too large" {
    let a = anyValue<Int64>()
    let b = anyValue<Int64>()
    assert(a <= 1 || b <= 1 || a + b != -9223372036854775808)
}

@Cases { count: 1000 }
test "a difference past Int64" {
    let a = anyValue<Int64>()
    let b = anyValue<Int64>()
    assert((a < b) == (a - b < 0))
}

@Cases { count: 1000 }
test "two equal numbers" {
    let a = anyValue<Int64>()
    let b = anyValue<Int64>()
    assert(a != b || a < 1000)
}

@Cases { count: 1000 }
test "NaN" {
    let x = anyValue<Float64>()
    assert(x == x)
}

@Cases { count: 1000 }
test "an infinity" {
    let x = anyValue<Float64>()
    assert(x != 1.0 / 0.0)
}

@Cases { count: 1000 }
test "minus zero" {
    let x = anyValue<Float64>()
    assert(x != 0.0 || 1.0 / x > 0.0)
}

@Cases { count: 1000 }
test "the largest Float64" {
    let x = anyValue<Float64>()
    assert(!(x > 1.0e308) || x == 1.0 / 0.0)
}

@Cases { count: 1000 }
test "a subnormal" {
    let x = anyValue<Float64>()
    assert(x <= 0.0 || x > 1.0e-310)
}

@Cases { count: 1000 }
test "the largest Float32" {
    let x = Float64(anyValue<Float32>())
    assert(!(x > 3.4e38) || x == 1.0 / 0.0)
}

@Cases { count: 1000 }
test "an empty text" {
    assert(anyValue<String>() != "")
}

@Cases { count: 1000 }
test "a zero byte" {
    assert(!anyValue<String>().contains("\u{0}"))
}

@Cases { count: 1000 }
test "four bytes" {
    for c in anyValue<String>().chars() {
        assert(Int64(c) < 65536)
    }
}

@Cases { count: 1000 }
test "a long text" {
    assert(anyValue<String>().byteLength < 200)
}

@Cases { count: 1000 }
test "a long array" {
    assert(anyValue<Array<UInt8>>().length < 250)
}

@Cases { count: 1000 }
test "two equal texts" {
    let a = anyValue<String>()
    assert(a.byteLength < 2 || anyValue<String>() != a)
}

@Cases { count: 1000 }
test "the ends of a range" {
    let n = anyValue<Percent>()
    assert(n != 997)
}

@Cases { count: 1000 }
test "the longest name" {
    assert(anyValue<Name>().byteLength != 40)
}

@Cases { count: 1000 }
test "a number of another file" {
    assert(code(anyValue<Int64>()) == 0)
}

@Cases { count: 1000 }
test "a float of another file" {
    assert(weight(anyValue<Float64>()) == 0)
}
"#;
    let dir = scratch("forgotten");
    std::fs::write(dir.join("code.vyrn"), CODE).unwrap();
    let file = dir.join("t.vyrn");
    std::fs::write(&file, FAULTS).unwrap();
    let out = vyrn().arg("test").arg(&file).output().unwrap();
    let said = norm(&out.stdout);
    let missed: Vec<&str> = said.lines().filter(|l| l.contains("... ok")).collect();
    assert!(missed.is_empty(), "{missed:#?}");
    assert!(
        said.ends_with("\n0 passed, 25 failed\n"),
        "{said}{}",
        norm(&out.stderr)
    );
}

/// A kept case with one value of it chosen anew reaches a line that no 100 runs reach.
#[test]
fn fuzzing_puts_a_forgotten_value_in_each_place() {
    const THREE: &str = r#"import { assert } from "std/assert"
import { anyValue } from "std/test/values"

type Three = { a: Int64, b: Int64, c: Float64 }

fn read(t: Three) -> Int64 {
    if t.a != 9223372036854775807 {
        return 0
    }
    if t.b != 4294967296 {
        return 1
    }
    if t.c == t.c {
        return 2
    }
    return 3
}

test "three" {
    assert(read(anyValue<Three>()) < 3)
}
"#;
    let (_, said) = tested("three", THREE, &["--fuzz", "30"]);
    let found = "Three { a: 9223372036854775807, b: 4294967296, c: 0.0 / 0.0 }";
    assert!(said.contains(found), "{said}");
}

#[test]
fn a_case_that_fuzzing_finds_is_kept_and_repeated() {
    const DEEP: &str = r#"
import { assert } from "std/assert"
import { anyValue } from "std/test/values"

fn read(b: Array<UInt8>) -> Int64 {
    if b.length < 3 {
        return 0
    }
    if b[0] != 'V' {
        return 1
    }
    if b[1] != 'Y' {
        return 2
    }
    return 10 / (Int64(b[2]) - 9)
}

test "any bytes" {
    let b = anyValue<Array<UInt8>>()
    assert(read(b) < 100)
}
"#;
    let dir = scratch("fuzz");
    let file = dir.join("t.vyrn");
    std::fs::write(&file, DEEP).unwrap();
    let run = |args: &[&str]| {
        let out = vyrn().arg("test").arg(&file).args(args).output().unwrap();
        norm(&out.stdout)
    };
    assert_eq!(
        run(&[]),
        "test \"any bytes\" ... ok (100 runs)\n\n1 passed, 0 failed\n"
    );
    let found = "test \"any bytes\" ... FAILED: division by zero\n    line 19: b = [86, 89, 9]\n";
    let fuzzed = run(&["--fuzz", "60"]);
    assert!(fuzzed.starts_with(found), "{fuzzed}");
    let kept = std::fs::read_to_string(dir.join("cases/t.txt")).unwrap();
    assert!(
        kept.starts_with("test \"any bytes\"\n# b = [86, 89, 9]\n"),
        "{kept}"
    );
    assert!(run(&[]).starts_with(found), "the kept case fails again");
}

/// `--fuzz` changes a value to what the code compared it with, so it gets past values that the
/// code computes and that stand in no file.
#[test]
fn fuzzing_learns_from_what_the_code_compares() {
    const COMPUTED: &str = r#"
import { assert } from "std/assert"
import { anyValue } from "std/test/values"

type Order = { id: UInt32, name: String, lines: Array<Int64> }

fn checksum(s: String) -> Int64 {
    let mut h = 5381
    for b in s.bytes() {
        h = (h * 33 + Int64(b)) % 1000000007
    }
    return h
}

test "a checksum beside its text" {
    let (s, code) = (anyValue<String>(), anyValue<Int64>())
    assert(s.byteLength < 4 || code != checksum(s))
}

test "two numbers that fit together" {
    let (a, b) = (anyValue<Int64>(), anyValue<UInt32>())
    assert(a < 5000000 || a + 77 != Int64(b) * 3)
}

test "a computed float" {
    let (n, x) = (anyValue<Int32>(), anyValue<Float64>())
    assert(n < 10 || x != Float64(n) * 1.37 + 0.11)
}

test "a text made from a number" {
    let (n, s) = (anyValue<UInt8>(), anyValue<String>())
    assert(n < 10 || s != "user-\{n}-\{Int64(n) * 7}")
}

test "a key of a map" {
    let (n, m) = (anyValue<UInt16>(), anyValue<Map<String, Int64>>())
    assert(n < 100 || !m.has("key\{n}"))
}

test "three conditions inside each other" {
    let o = anyValue<Order>()
    if o.lines.length == 3 {
        if o.lines[1] * 5 == Int64(o.id) + 123457 {
            assert(o.name != "id \{o.id % 1000}")
        }
    }
}

test "the start of a text" {
    let (n, s) = (anyValue<UInt16>(), anyValue<String>())
    assert(n < 100 || !s.startsWith("v\{n}:"))
}
"#;
    let (_, said) = tested("compared", COMPUTED, &["--fuzz", "30"]);
    for found in ["\"user-10-70\"", "\"v100:\"", "13.81", "0 passed, 7 failed"] {
        assert!(said.contains(found), "{found}: {said}");
    }
}

/// `vyrn test` under the free audit keeps module state for the tests, and fails where memory is
/// left once they passed: here, what a task that never ends holds.
#[test]
fn the_free_audit_looks_after_the_tests_of_a_file() {
    let dir = std::env::temp_dir().join(format!("vyrn-audit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let run = |name: &str, source: &str| {
        let file = dir.join(name);
        std::fs::write(&file, source).expect("write the program");
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_vyrn"))
            .arg("test")
            .arg(&file)
            .env("VYRN_LEAK_CHECK", "1")
            .output()
            .expect("vyrn test");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        (
            out.status.success(),
            text + &String::from_utf8_lossy(&out.stderr),
        )
    };
    let state = "import { assertEq } from \"std/assert\"\nlet kept = \"a\\{3}\"\n\
                 test \"state\" { assertEq(kept, \"a3\") }\n";
    let (passed, said) = run("state.vyrn", state);
    assert!(passed, "{said}");
    let asked = "import { assertEq } from \"std/assert\"\n\
                 fn bad(n: Int64) -> Result<String, String> { return Err(\"no\\{n}\") }\n\
                 fn some(n: Int64) -> Option<String> { return Some(\"s\\{n}\") }\n\
                 test \"asked\" { assertEq(bad(1).isSuccess(), false) assertEq(some(1).isSuccess(), true) }\n";
    let (passed, said) = run("asked.vyrn", asked);
    assert!(passed, "{said}");
    let stuck = "import { permits, Permits } from \"std/task/permits\"\n\
                 fn hold(p: Permits) -> Int64 { let a = await p.take() let b = await p.take() return 1 }\n\
                 test \"stuck\" { let p = permits(1) let t = fork hold(p) }\n";
    let (passed, said) = run("stuck.vyrn", stuck);
    assert!(!passed && said.contains("never freed"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
