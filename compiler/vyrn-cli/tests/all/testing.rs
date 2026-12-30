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
/// skipped rather than failing every importer's build (`std/vyx-hints`'s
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
