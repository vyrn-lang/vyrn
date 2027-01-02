//! `extern "library" fn` over the C library of `tests/clib`: `vyrn run` and the
//! native binary print the same bytes, clang holds each declaration to the
//! header, and a target with no C refuses the program. The refusals of a
//! signature are in `tests/check`.
//!
//! Each test needs clang, and skips without it, loudly under
//! `VYRN_REQUIRE_TOOLS`.

use crate::common;
use common::*;
use std::path::Path;

/// What `tests/clib/main.vyrn` prints.
const PRINTS: &str = "\
-7
false true 1.5
42 true 2.5
7.0 0.0
2 4 6 1099511627779
-1 0 3
3 233 0
world
none
ab
7 unnamed
42 café
free 42
none
2.5 false true 3
";

/// What `tests/clib/lent.vyrn` prints.
const LENT: &str = "\
123
10
-5.25
true false
one 3
é 2
two 3
5 with nothing
-1 with something
";

/// What `tests/clib/waits.vyrn` prints.
const WAITS: &str = "\
40 texts
another task runs
4.0
[2, 4] world none
-1 7
";

fn library() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clib")
}

fn clang() -> Option<()> {
    let found = vyrn_codegen::toolchain::find_clang();
    require_tools("clang", "CLANG", found).map(drop)
}

/// A program over `c/shapes.h`, in a directory of its own.
fn placed(tag: &str, program: &str) -> Scratch {
    let dir = scratch(tag);
    let manifest = std::fs::read_to_string(library().join("vyrn.von")).expect("read vyrn.von");
    let c = library().join("c").to_string_lossy().replace('\\', "/");
    let manifest = (manifest.replace("[\"c\"]", &format!("[{c:?}]")))
        .replace("\"c/shapes.c\"", &format!("{:?}", format!("{c}/shapes.c")));
    std::fs::write(dir.join("vyrn.von"), manifest).expect("write vyrn.von");
    std::fs::write(dir.join("main.vyrn"), program).expect("write main.vyrn");
    dir
}

/// What the command `args` says of [`placed`]'s program: whether it succeeded, and stderr.
fn said(tag: &str, program: &str, args: &[&str]) -> (bool, String) {
    let dir = placed(tag, program);
    let out = (vyrn().args(args).arg("main.vyrn"))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    (out.status.success(), norm(&out.stderr))
}

#[test]
fn a_run_calls_the_library() {
    let Some(()) = clang() else { return };
    for (program, prints) in [
        ("main.vyrn", PRINTS),
        ("lent.vyrn", LENT),
        ("waits.vyrn", WAITS),
    ] {
        let out = (vyrn().args(["run", program]))
            .env("VYRN_LEAK_CHECK", "1")
            .current_dir(library())
            .output()
            .expect("run vyrn");
        assert_eq!(norm(&out.stderr), "");
        assert_eq!(norm(&out.stdout), prints);
    }
}

/// C cannot say that it keeps a function, calls it on another thread or leaves out a pointer, so
/// the program ends there.
#[test]
fn a_function_that_c_may_not_call_ends_the_program() {
    let Some(()) = clang() else { return };
    let after = " calls a function of the program after its own call ended, or on another thread (main.vyrn:2)\n";
    let rows = [
        (
            "keep(by: fn(Int64) -> Int64)\nextern \"shapes\" fn kept(n: Int64) -> Int64",
            "keep(x -> x)\n    kept(1)",
            format!("error: keep{after}"),
        ),
        (
            "counter_visit(c: counter, d: Option<void>, see: fn(counter, Option<void>))\n\
             extern \"shapes\" type counter\nextern \"shapes\" type void\n\
             extern \"shapes\" fn counter_new(start: Int64) -> counter",
            "counter_visit(counter_new(1), None, (c, d) -> {})",
            "error: counter_visit gives NULL to a function of the program, whose declaration has \
             no Option (main.vyrn:2)\n"
                .to_string(),
        ),
        (
            "fold(n: Int64, by: fn(Int64, Int32) -> Int64) -> Int64",
            "let xs = [1, 2]\n    print(fold(3, (sum, i) -> sum + xs[Int64(i)]))",
            "error: array index 2 out of bounds\n".to_string(),
        ),
    ];
    for (sig, call, says) in rows {
        let program = format!(
            "import {{ print }} from \"std/io\"\nextern \"shapes\" fn {sig}\n\
             fn main() -> Int64 {{\n    print(\"before\")\n    {call}\n    return 0\n}}\n"
        );
        for said in ends(&placed("clib-stray", &program), &says) {
            assert_eq!(said, says);
        }
    }
    // The library may not go on after a trap of the function, so no task of a server does.
    let program = r#"
import { print } from "std/io"
import { Listener } from "std/sockets"
import { sleep } from "std/task"
import { Duration } from "std/time/duration"

extern "shapes" fn fold(n: Int64, by: fn(Int64, Int32) -> Int64) -> Int64

fn work(xs: Array<Int64>) -> Int64 {
    await sleep(Duration.millis(5))
    return fold(3, (sum, i) -> sum + xs[Int64(i)])
}

fn main() -> Int64 {
    if let Ok(l) = await Listener.open("127.0.0.1", 0) {
        print("before")
        let t = fork work([1, 2])
        await sleep(Duration.millis(500))
        print("after")
    }
    return 0
}
"#;
    ends(
        &placed("clib-serves", program),
        "array index 2 out of bounds",
    );
    // What the program printed is not written from another thread.
    let program = "extern \"shapes\" fn apart(by: fn(Int64) -> Int64) -> Int64\n\
                   fn main() -> Int64 { return apart(x -> x) }\n";
    let (ok, err) = said("clib-apart", program, &["run"]);
    assert!(
        !ok && err.starts_with("error: apart calls a function of the program after"),
        "{err}"
    );
}

/// What `main` got from C may be an address, which a copy of the memory does not make its own.
#[test]
fn workers_are_refused_when_main_calls_c() {
    let Some(()) = clang() else { return };
    let program = r#"
import { Request, Response } from "std/http"

extern "shapes" fn flip(on: Bool) -> Bool

let mut on = false

fn main() -> Int64 {
    on = flip(on)
    return 0
}

fn handle(req: Request) -> Response {
    return Response.text(200, "text/plain", "\{on}")
}
"#;
    let args = ["serve", "--port", "0", "--workers", "2"];
    let (ok, err) = said("clib-workers", program, &args);
    assert!(
        !ok && err.contains("calls the library `shapes` before it serves"),
        "{err}"
    );
}

/// A library goes on when the function returns, so no `await` helps.
#[test]
fn a_function_lent_to_a_library_does_not_wait() {
    let Some(()) = clang() else { return };
    let program = r#"
import { print } from "std/io"
import { sleep } from "std/task"
import { Duration } from "std/time/duration"

extern "shapes" fn fold(n: Int64, by: fn(Int64, Int32) -> Int64) -> Int64

fn slow(sum: Int64, i: Int32) -> Int64 {
    await sleep(Duration.millis(1))
    return sum
}

fn main() -> Int64 {
    print(fold(2, slow))
    return await fold(2, (sum, i) -> await slow(sum, i))
}
"#;
    let (ok, err) = said("clib-waits", program, &["check"]);
    let refused = err
        .matches("`fold` waits only because it calls `by` with no `await`")
        .count();
    assert!(!ok && refused == 2, "{err}");
}

/// A library's C is described in the library's directory, and runs only where
/// the project names it.
#[test]
fn a_library_brings_its_own_c() {
    let Some(()) = clang() else { return };
    let dir = scratch("clib-from");
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).expect("make lib");
    let write = |at: &Path, text: &str| std::fs::write(at, text).expect("write a file");
    write(&lib.join("one.h"), "int one(void);\n");
    write(
        &lib.join("one.c"),
        "#include \"one.h\"\nint one(void) { return 1; }\n",
    );
    write(
        &lib.join("vyrn.von"),
        r#"import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"
Project {
    libraries: ["one": CLibrary { headers: ["one.h"], include: ["."], sources: ["one.c"] }],
}
"#,
    );
    write(
        &lib.join("one.vyrn"),
        "extern \"one\" fn one() -> Int32\nexport fn first() -> Int32 { return one() }\n",
    );
    write(
        &dir.join("main.vyrn"),
        "import { print } from \"std/io\"\nimport { first } from \"./lib/one\"\nfn main() -> Int64 {\n    print(first())\n    return 0\n}\n",
    );
    let run = |manifest: &str| {
        write(&dir.join("vyrn.von"), manifest);
        let out = (vyrn().args(["run", "main.vyrn"]))
            .current_dir(&dir)
            .output()
            .expect("run vyrn");
        (norm(&out.stdout), norm(&out.stderr))
    };
    assert_eq!(
        run(r#"import type { Project } from "std/project"
Project { libraries: ["one": Package { from: "lib" }] }
"#),
        ("1\n".to_string(), String::new())
    );
    let (_, refused) = run(r#"import type { Project } from "std/project"
Project {}
"#);
    assert!(refused.contains("no library `one`"), "{refused}");
}

/// A project of two libraries: a call into `waits` ends once one into `marks` says so, or after
/// ten seconds.
fn two_libraries(dir: &Path) {
    for (name, text) in [
        ("waits.h", "int waited(void);\n"),
        (
            "waits.c",
            r#"#include "waits.h"
#include <time.h>
volatile int inside, told;
int waited(void) {
    time_t start = time(NULL);
    inside = 1;
    while (!told && time(NULL) - start < 10) {}
    return told;
}
"#,
        ),
        ("marks.h", "int seen(void);\nvoid mark(void);\n"),
        (
            "marks.c",
            r#"#include "marks.h"
extern volatile int inside, told;
int seen(void) { return inside; }
void mark(void) { told = 1; }
"#,
        ),
        (
            "vyrn.von",
            r#"import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"

Project {
    libraries: [
        "waits": CLibrary { headers: ["waits.h"], include: ["."], sources: ["waits.c"] },
        "marks": CLibrary { headers: ["marks.h"], include: ["."], sources: ["marks.c"] },
    ],
}
"#,
        ),
        (
            "main.vyrn",
            r#"import { print } from "std/io"
import { beside } from "std/parallel"

extern "waits" fn waited() -> Int32
extern "marks" fn seen() -> Int32
extern "marks" fn mark()

fn main() -> Int64 {
    let Some(line) = beside<Int64, Int32>(line -> {
        line.send(waited())
    }) else {
        return 1
    }
    while seen() == 0 {}
    mark()
    print(line.wait() ?? -1)
    return 0
}
"#,
        ),
    ] {
        std::fs::write(dir.join(name), text).expect("write a file");
    }
}

/// A project of one library that two threads call, each lending it a function that reads the
/// thread's own array. `most` is how many calls ran at once.
fn one_library(dir: &Path) {
    for (name, text) in [
        (
            "solo.h",
            "#include <stdint.h>\nint64_t each(int64_t n, int64_t (*of)(int64_t));\nint most(void);\n",
        ),
        (
            "solo.c",
            r#"#include "solo.h"
static volatile int inside, top;
int64_t each(int64_t n, int64_t (*of)(int64_t)) {
    int64_t sum = 0;
    inside++;
    for (int64_t i = 0; i < n; i++) {
        if (inside > top) top = inside;
        sum += of(i % 3);
    }
    inside--;
    return sum;
}
int most(void) { return top; }
"#,
        ),
        (
            "vyrn.von",
            r#"import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"

Project {
    libraries: [
        "solo": CLibrary { headers: ["solo.h"], include: ["."], sources: ["solo.c"] },
    ],
}
"#,
        ),
        (
            "main.vyrn",
            r#"import { print } from "std/io"
import { beside } from "std/parallel"

extern "solo" fn each(n: Int64, of: fn(Int64) -> Int64) -> Int64
extern "solo" fn most() -> Int32

fn sums(own: Array<Int64>) -> Int64 {
    let mut sum = 0
    for _ in 0..200 {
        sum += each(300, i -> own[i])
    }
    return sum
}

fn main() -> Int64 {
    let Some(line) = beside<Int64, Int64>(line -> {
        line.send(sums([1, 2, 3]))
    }) else {
        return 1
    }
    print(sums([10, 20, 30]))
    print(line.wait() ?? -1)
    print(most())
    return 0
}
"#,
        ),
    ] {
        std::fs::write(dir.join(name), text).expect("write a file");
    }
}

const ONE: &str = "1200000\n120000\n1\n";

#[test]
fn two_threads_take_turns_in_one_library() {
    let Some(()) = clang() else { return };
    let dir = scratch("clib-one");
    one_library(&dir);
    let out = (vyrn().args(["run", "main.vyrn"]))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    assert_eq!(
        (norm(&out.stdout), norm(&out.stderr)),
        (ONE.into(), String::new())
    );
}

/// One thread at a time is in a library, and a call into one holds up no other library.
#[test]
fn a_long_call_holds_its_own_library_alone() {
    let Some(()) = clang() else { return };
    let dir = scratch("clib-two");
    two_libraries(&dir);
    let out = (vyrn().args(["run", "main.vyrn"]))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    assert_eq!(
        (norm(&out.stdout), norm(&out.stderr)),
        ("1\n".into(), String::new())
    );
}

#[test]
#[ignore = "needs clang, wasm2c and simde"]
fn a_native_binary_calls_the_library() {
    let Some(()) = clang() else { return };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let w2c = vyrn_codegen::toolchain::wasm2c_from(&root).expect("a readable toolchain");
    let simde = vyrn_codegen::toolchain::simde_from(&root).map(|(p, _)| p);
    let (Some(w2c), Some(simde)) = (
        require_tools("wasm2c", "VYRN_WASM2C", w2c.map(|t| t.exe)),
        require_tools("simde", "VYRN_SIMDE", simde),
    ) else {
        return;
    };
    let dir = scratch("clib-native");
    let exe = dir.join("main.exe");
    let two = scratch("clib-two-native");
    two_libraries(&two);
    let one = scratch("clib-one-native");
    one_library(&one);
    for by in [None, Some("--clang")] {
        for (from, program, prints) in [
            (library(), "main.vyrn", PRINTS),
            (library(), "lent.vyrn", LENT),
            (two.to_path_buf(), "main.vyrn", "1\n"),
            (one.to_path_buf(), "main.vyrn", ONE),
        ] {
            let built = (vyrn().args(["build", program, "-o"]).arg(&exe).args(by))
                .env("VYRN_WASM2C", &w2c)
                .env("VYRN_SIMDE", &simde)
                .current_dir(from)
                .output()
                .expect("run vyrn build");
            assert!(built.status.success(), "{}", norm(&built.stderr));
            let out = std::process::Command::new(&exe).output().expect("run it");
            assert_eq!(norm(&out.stderr), "");
            assert_eq!(norm(&out.stdout), prints);
        }
    }
}

/// Each declaration that disagrees with the header is refused at its line.
#[test]
fn clang_holds_a_declaration_to_the_header() {
    let Some(()) = clang() else { return };
    let rows = [
        (
            "half(x: Float32, y: Float32) -> Float32",
            "let r = half(1.0, 2.0)",
            "too many arguments",
        ),
        (
            "half(x: Array<Float32>) -> Float32",
            "let r = half([1.0])",
            "too many arguments",
        ),
        ("narrow2() -> Int8", "let r = narrow2()", "undeclared"),
        (
            "length(text: Int64) -> Int32",
            "let r = length(1)",
            "integer to pointer conversion",
        ),
        (
            "sum(xs: Array<Int64>) -> Int32",
            "let r = sum([1])",
            "loses integer precision",
        ),
        (
            "total(xs: Array<Int32>) -> Float64",
            "let r = total([1])",
            "incompatible pointer types",
        ),
        (
            "flip(on: Bool)",
            "flip(true)",
            "flip returns a value, and its declaration none",
        ),
        (
            "flip(on: Bool) -> String",
            "let r = flip(true)",
            "flip returns no text",
        ),
        (
            "counter_free(c: other)",
            "if let Some(o) = made() { counter_free(o) }",
            "'other'",
        ),
    ];
    for (k, (sig, call, says)) in rows.iter().enumerate() {
        let program = format!(
            "extern \"shapes\" type other\n\
             extern \"shapes\" fn made() -> Option<other>\n\
             extern \"shapes\" fn {sig}\n\
             fn main() -> Int64 {{\n    {call}\n    return 0\n}}\n"
        );
        let (ok, said) = said("clib-header", &program, &["run"]);
        assert!(!ok, "{sig} runs");
        assert!(
            said.starts_with("error: library `shapes`: clang refused it\n"),
            "row {k}, {sig}:\n{said}"
        );
        assert!(said.contains(says), "row {k}, {sig}:\n{said}");
        assert!(said.contains("main.vyrn:"), "row {k}, {sig}:\n{said}");
    }
}

/// The files of a library in a repository are pinned as a module is: fetched once, held to
/// their hash, vendored, and moved only by `vyrn update`.
#[test]
fn a_package_brings_its_c_from_a_repository() {
    let Some(()) = clang() else { return };
    let dir = scratch("clib-package");
    let (repo, app) = (dir.join("git/someone/triple"), dir.join("app"));
    std::fs::create_dir_all(repo.join("lib/c")).expect("make the repository");
    std::fs::create_dir_all(&app).expect("make the project");
    let write = |at: &Path, text: &str| std::fs::write(at, text).expect("write a file");
    let git = |args: &[&str]| {
        let who = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ];
        let out = (std::process::Command::new("git").args(who).args(args))
            .current_dir(&repo)
            .output()
            .expect("run git");
        assert!(out.status.success(), "{}", norm(&out.stderr));
    };
    let commit = |times: u32| {
        let c = format!("#include \"t.h\"\nint times(int x) {{ return {times} * x; }}\n");
        write(&repo.join("lib/c/t.c"), &c);
        git(&["add", "."]);
        git(&["commit", "-qm", "times"]);
        git(&["tag", "-f", "v1"]);
    };
    write(&repo.join("lib/c/t.h"), "int times(int x);\n");
    write(&repo.join("README"), "no part of the library\n");
    write(
        &repo.join("lib/vyrn.von"),
        r#"import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"
Project {
    libraries: ["t": CLibrary { headers: ["t.h"], include: ["c"], sources: ["c/t.c"] }],
}
"#,
    );
    git(&["init", "-q"]);
    commit(3);
    let spec = "github:someone/triple@v1/lib";
    write(
        &app.join("vyrn.von"),
        &format!(
            r#"import type {{ Project }} from "std/project"
Project {{ libraries: ["t": Package {{ from: "{spec}" }}] }}
"#
        ),
    );
    write(
        &app.join("main.vyrn"),
        "import { print } from \"std/io\"\nextern \"t\" fn times(x: Int32) -> Int32\n\
         fn main() -> Int64 {\n    print(times(14))\n    return 0\n}\n",
    );
    let base = dir.join("git").to_string_lossy().replace('\\', "/");
    let base = format!(
        "url.file://{}{base}/.insteadOf",
        if base.starts_with('/') { "" } else { "/" }
    );
    let at = |home: &str, args: &[&str]| {
        let home = dir.join(home);
        std::fs::create_dir_all(&home).expect("make the home");
        let out = (vyrn().args(args))
            .current_dir(&app)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", &base)
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .output()
            .expect("run vyrn");
        (norm(&out.stdout), norm(&out.stderr))
    };
    let run = ["run", "main.vyrn"];
    let offline = ["run", "--offline", "main.vyrn"];
    let printed = |s: &str| (s.to_string(), String::new());
    assert!(at("a", &offline).1.contains("is not in vyrn.lock"));
    assert_eq!(at("a", &run), printed("42\n"));
    let pin = || std::fs::read_to_string(app.join("vyrn.lock")).expect("read the lock");
    let first = pin();
    assert!(
        first.starts_with(&format!("{spec}\thttps://github.com/someone/triple/tree/"))
            && first.contains("/lib\t"),
        "{first}"
    );
    // The tag moves, and the program does not.
    commit(4);
    assert_eq!(at("a", &offline), printed("42\n"));
    assert!(at("b", &offline).1.contains("is not cached"));
    at("a", &["vendor"]);
    assert_eq!(at("b", &offline), printed("42\n"));
    at("a", &["update", "t"]);
    assert_ne!(pin(), first);
    assert_eq!(at("a", &run), printed("56\n"));
    // Another hash than the lock's is refused.
    let sha = pin()
        .trim()
        .rsplit('\t')
        .next()
        .unwrap_or_default()
        .to_string();
    write(
        &app.join("vyrn.lock"),
        &pin().replace(&sha, &"0".repeat(64)),
    );
    assert!(at("c", &run).1.contains("the upstream changed"));
}

/// A record has the memory order of C, so it crosses by value, by address and in an array.
#[test]
fn a_record_crosses_as_the_library_has_it() {
    let Some(()) = clang() else { return };
    let out = (vyrn().args(["run", "records.vyrn"]))
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(library())
        .output()
        .expect("run vyrn");
    assert_eq!(norm(&out.stderr), "");
    assert_eq!(
        norm(&out.stdout),
        "254 253 252 150\n2.0 1.5 -1 3.0 true\n7.0\ntrue false true\n264\n"
    );
}

/// Each record that disagrees with the header is refused at its line.
#[test]
fn clang_holds_a_record_to_the_header() {
    let Some(()) = clang() else { return };
    let rows = [
        (
            "g: UInt8, r: UInt8, b: UInt8, a: UInt8",
            "color.g has another type or place in C",
        ),
        (
            "r: UInt8, g: UInt8, b: UInt8, a: Int8",
            "color.a has another type or place in C",
        ),
        (
            "r: UInt8, g: UInt8, b: UInt8, x: UInt8",
            "no member named 'x'",
        ),
        (
            "r: UInt8, g: UInt8, b: UInt8",
            "color has other fields in C",
        ),
        (
            "r: Array<UInt8, 2>, b: UInt8, a: UInt8",
            "color.r has another type or place in C",
        ),
    ];
    for (fields, says) in rows {
        let program = format!(
            "// A line before it.\nextern \"shapes\" type color = {{ {fields} }}\n\
             extern \"shapes\" fn reds(cs: Array<color>) -> Int32\n\
             fn main() -> Int64 {{ return Int64(reds([])) }}\n"
        );
        let (ok, said) = said("clib-record", &program, &["run"]);
        assert!(!ok, "{fields} runs");
        assert!(
            said.contains(says) && said.contains("main.vyrn:2:"),
            "{fields}:\n{said}"
        );
    }
}

/// A field in the padding between two others moves none and leaves the size as it is, and its value
/// would be lost.
#[test]
fn clang_refuses_a_record_that_leaves_out_a_field() {
    let Some(()) = clang() else { return };
    let program = "extern \"shapes\" type mixed = { s: Float32, m: Float64, tag: Int8 }\n\
        // `on` stands between these two.\n\
        extern \"shapes\" type body = { first: mixed, axes: Array<Float32, 3>, owner: Int64 }\n\
        extern \"shapes\" fn body_weight(b: body) -> Float64\n\
        fn main() -> Int64 {\n    let m = mixed { s: 1.0, m: 1.0, tag: 1 }\n    \
        body_weight(body { first: m, axes: [1.0, 1.0, 1.0], owner: 0 })\n    return 0\n}\n";
    let (ok, said) = said("clib-gap", program, &["run"]);
    assert!(!ok, "a body with no `on` runs");
    assert!(
        said.contains("main.vyrn:3:") && said.contains("VYRN_HAS_NO_MORE_FIELDS(body"),
        "{said}"
    );
}

/// The type of a library says which keys it has, and a project may bring its own type.
#[test]
fn a_module_of_the_project_builds_a_library() {
    let Some(()) = clang() else { return };
    let dir = scratch("clib-by");
    let write = |at: &str, text: &str| std::fs::write(dir.join(at), text).expect("write a file");
    write(
        "answers.vyrn",
        r#"import { built, ForeignLibrary, inputFolder, outputFile, refusedLibrary, BuildStep, WrittenFile } from "std/foreign"
import { Translation } from "std/generator/checked-code"
import { Library } from "std/project"

/// A library with one function, which gives `answer`.
export type Answers = {
    export answer: String = "",
    export question: String = "",
}

impl Library for Answers {}

export gen fn library(lib: ForeignLibrary) -> Translation {
    if lib.settings.length != 1 || lib.settings[0].name != "answer" {
        return refusedLibrary("it has one key, `answer`")
    }
    let text = "const char* \{lib.calls[0].entry}(unsigned char* m, unsigned long long* s) { s[0] = \{lib.settings[0].values[0]}; return 0; }"
    let mut args = ["-c", "-o", outputFile(), "\{inputFolder()}/a.c"]
    if lib.host != "windows" { args.push("-fPIC") }
    return built(
        [BuildStep {
            tool: "clang",
            args: args,
            offline: [],
            files: [WrittenFile { name: "a.c", text: text }],
            kept: [],
            advice: [],
        }],
        [],
    )
}
"#,
    );
    write(
        "main.vyrn",
        "extern \"deep\" fn thought() -> Int64\nimport { print } from \"std/io\"\nfn main() -> Int64 {\n    print(thought())\n    return 0\n}\n",
    );
    let run = |key: &str| {
        write(
            "vyrn.von",
            &format!(
                r#"import type {{ Project }} from "std/project"
import type {{ Answers }} from "./answers"
Project {{ libraries: ["deep": Answers {{ {key} }}] }}
"#
            ),
        );
        let out = (vyrn().args(["run", "main.vyrn"]))
            .current_dir(&dir)
            .output()
            .expect("run vyrn");
        (norm(&out.stdout), norm(&out.stderr))
    };
    assert_eq!(run(r#"answer: "42""#), ("42\n".to_string(), String::new()));
    let (_, refused) = run(r#"question: "6x9""#);
    assert_eq!(refused, "error: library `deep`: it has one key, `answer`\n");
    write(
        "vyrn.von",
        r#"import type { Project } from "std/project"
import type { Answers } from "./none"
Project { libraries: ["deep": Answers {}] }
"#,
    );
    let out = (vyrn().args(["run", "main.vyrn"]))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    let refused = norm(&out.stderr);
    assert!(
        refused.contains("vyrn.von:") && refused.contains("cannot load `"),
        "{refused}"
    );
}

/// A NULL the declaration does not admit, a text that is not UTF-8 and one that
/// holds a NUL each end the program, and name the function.
#[test]
fn a_value_that_breaks_its_declaration_ends_the_program() {
    let Some(()) = clang() else { return };
    let rows = [
        (
            "shapes",
            "missing() -> String",
            "missing()",
            "missing gave NULL, and its declaration has no Option (main.vyrn:1)",
        ),
        (
            "shapes",
            "latin() -> String",
            "latin()",
            "the text that latin gives is not UTF-8",
        ),
        (
            "text",
            "strstr(a: String, b: String) -> Option<String>",
            "strstr(\"a\\u{0}b\", \"b\") ?? \"\"",
            "strstr takes a text that holds a NUL, where C would end it (main.vyrn:1)",
        ),
    ];
    for (library, sig, call, says) in rows {
        let program = format!(
            "extern \"{library}\" fn {sig}\n\
             fn main() -> Int64 {{\n    print(\"before\")\n    print({call})\n    return 0\n}}\n\
             import {{ print }} from \"std/io\"\n"
        );
        ends(&placed("clib-value", &program), says);
    }
}

/// The host ends such a program, and not a check of its own. A project would refuse it.
#[test]
fn a_page_s_function_ends_a_program_that_printed() {
    let program = "extern fn pageTitle() -> Int64\n\
                   fn main() -> Int64 {\n    print(\"before\")\n    return pageTitle()\n}\n\
                   import { print } from \"std/io\"\n";
    let says = "error: extern `pageTitle` is not available on this target\n";
    let dir = scratch("clib-page");
    std::fs::write(dir.join("main.vyrn"), program).expect("write main.vyrn");
    ends(&dir, says);
}

/// A build is deterministic, so a generator calls no C.
#[test]
fn a_generator_calls_no_c() {
    let program = "extern \"shapes\" fn half(x: Float32) -> Float32\n\
                   gen fn g() -> String { return \"\\{half(1.0)}\" }\n\
                   fn main() -> Int64 { return 0 }\n";
    let (ok, said) = said("clib-gen", program, &["check"]);
    assert!(!ok);
    assert!(
        said.contains("which calls the foreign function `half`"),
        "{said}"
    );
}

/// A wasm module has no C. A declaration it does not reach costs it nothing.
#[test]
fn a_wasm_build_that_reaches_c_is_refused() {
    let program = |call: &str| {
        format!(
            "extern \"shapes\" fn half(x: Float32) -> Float32\n\
             fn main() -> Int64 {{\n    {call}\n    return 0\n}}\n"
        )
    };
    let build = ["build", "--target", "wasm"];
    let (ok, refused) = said("clib-wasm", &program("half(1.0)"), &build);
    assert!(!ok);
    assert_eq!(
        refused,
        "error: `half` calls the library `shapes`, and a wasm module has it only with \
         `page: true` in vyrn.von: build it without `--target`, or run it with `vyrn run`\n"
    );
    assert_eq!(
        said("clib-wasm", &program(""), &build),
        (true, String::new())
    );
}

/// A page answers a call at once, and has no thread for one that waits.
#[test]
fn a_page_makes_no_call_on_another_thread() {
    let dir = scratch("clib-page");
    let manifest = r#"import type { Project } from "std/project"
import type { CLibrary } from "std/foreign/c"
Project { libraries: ["sums": CLibrary { page: true }] }
"#;
    std::fs::write(dir.join("vyrn.von"), manifest).expect("write vyrn.von");
    let program = "extern \"sums\" fn half(x: Float32) -> Float32 effects waits\n\
                   fn main() -> Int64 {\n    await half(1.0)\n    return 0\n}\n";
    std::fs::write(dir.join("main.vyrn"), program).expect("write main.vyrn");
    let out = (vyrn().args(["build", "--target", "wasm", "main.vyrn"]))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    assert_eq!(
        norm(&out.stderr),
        "error: `half` of the library `sums` has `effects waits`, which makes its call on \
         another thread, and a page has none for it: leave the clause out\n"
    );
}
