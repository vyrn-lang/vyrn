//! `extern "library"` over the Rust of `tests/rustlib`: `vyrn run` and the native binary print
//! the same bytes, and rustc holds each declaration to the crate.
//!
//! Each test needs clang, and skips without it, loudly under `VYRN_REQUIRE_TOOLS`. Cargo runs
//! the tests, so it is here.

use crate::common;
use common::*;
use std::path::Path;

/// What `tests/rustlib/main.vyrn` prints. The last line counts the values Rust has not ended.
const PRINTS: &str = "\
4295033335
1.5 false 5 -1
3.0 5.0 42
[été \u{0}] [] STRASSE
hello nobody, hello youhello you
3 one none
2 513
1 bytes are odd
there is nothing
fine
-7
4 9.0
3.0 1.5
3.0 1.5 955 true
none
1 2 7
a counts
none
7
2 1 1
123 60
10
one3 é2 three5
[ ]
6.5
0: 2 1.0, 1: 1 3.5
20000000
3.0
1 -1
2.0 -1.5
20.5
41
0
41
-1
0
";

/// What `tests/rustlib/waits.vyrn` prints.
const WAITS: &str = "\
another task runs
6
9
1.5 QUIET 8
42
2 pairs
1 bytes are odd
1 2 7
0
cancelled
";

fn project() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rustlib")
}

fn clang() -> Option<()> {
    let found = vyrn_codegen::toolchain::find_clang();
    require_tools("clang", "CLANG", found).map(drop)
}

/// `program`, a program over the crate `kinds`, in a directory of its own.
fn placed(tag: &str, program: &str) -> Scratch {
    let dir = scratch(tag);
    let from = project().to_string_lossy().replace('\\', "/");
    let manifest = std::fs::read_to_string(project().join("vyrn.json")).expect("read vyrn.json");
    // `rust/extra.rs` uses records that `kinds.vyrn` declares.
    let manifest = (manifest.replace("@./", &format!("@{from}/"))).replace("\"rust/extra.rs\"", "");
    std::fs::write(dir.join("vyrn.json"), manifest).expect("write vyrn.json");
    std::fs::write(dir.join("main.vyrn"), program).expect("write main.vyrn");
    dir
}

/// What the command `args` says of [`placed`]'s program: whether it succeeded, stdout and stderr.
fn said(tag: &str, program: &str, args: &[&str]) -> (bool, String, String) {
    let dir = placed(tag, program);
    let out = (vyrn().args(args).arg("main.vyrn"))
        .current_dir(&dir)
        .output()
        .expect("run vyrn");
    (out.status.success(), norm(&out.stdout), norm(&out.stderr))
}

#[test]
fn a_run_calls_the_crate() {
    let Some(()) = clang() else { return };
    for (program, prints) in [("main.vyrn", PRINTS), ("waits.vyrn", WAITS)] {
        let out = (vyrn().args(["run", program]))
            .env("VYRN_LEAK_CHECK", "1")
            .current_dir(project())
            .output()
            .expect("run vyrn");
        assert_eq!(norm(&out.stderr), "");
        assert_eq!(norm(&out.stdout), prints);
    }
}

/// The program that ends while a call runs keeps the memory the call reads.
#[test]
fn a_program_may_end_during_a_call() {
    let Some(()) = clang() else { return };
    let program = "import { print } from \"std/io\"\n\
                   import { sleep } from \"std/task\"\n\
                   import { Duration } from \"std/time/duration\"\n\
                   extern \"waits\" fn outlive(items: modify Array<UInt8>) effects waits\n\
                   fn fills() {\n    let mut items: Array<UInt8> = [1]\n    await outlive(items)\n}\n\
                   fn main() -> Int64 {\n    let t = fork fills()\n\
                   \x20   await sleep(Duration.millis(5))\n    print(\"before\")\n\
                   \x20   let xs = [1]\n    print(xs[xs.length + 1])\n    return 0\n}\n";
    let says = "error: array index 2 out of bounds\n";
    for said in ends(&placed("rustlib-during", program), says) {
        assert_eq!(said, says);
    }
}

/// A panic on another thread says what one on this thread says.
#[test]
fn a_panic_on_another_thread_ends_the_program() {
    let Some(()) = clang() else { return };
    let program = "import { print } from \"std/io\"\n\
                   extern \"waits\" fn boom(text: String) effects waits\n\
                   fn main() -> Int64 {\n    print(\"before\")\n    await boom(\"way\")\n    return 0\n}\n";
    let says = "error: the Rust function boom panicked at ";
    for said in ends(&placed("rustlib-aside", program), says) {
        assert!(said.ends_with(": no way (main.vyrn:2)\n"), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");
    }
}

/// Rust says nothing of its own, and what the program printed before is there.
#[test]
fn a_panic_of_rust_ends_the_program() {
    let Some(()) = clang() else { return };
    let program = "import { print } from \"std/io\"\n\
                   extern \"kinds\" fn boom(text: String)\n\
                   fn main() -> Int64 {\n    print(\"before\")\n    boom(\"way\")\n    return 0\n}\n";
    let file = Path::new("kinds").join("src").join("lib.rs");
    let says = format!(
        "error: the Rust function boom panicked at {}:",
        file.display()
    );
    for said in ends(&placed("rustlib-panic", program), &says) {
        assert!(said.ends_with(": no way (main.vyrn:2)\n"), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");
    }
}

/// Rust unwinds, and the program says what a check of its own says.
#[test]
fn a_trap_in_a_function_that_rust_calls_ends_the_program() {
    let Some(()) = clang() else { return };
    let program = "import { print } from \"std/io\"\n\
                   extern \"kinds\" fn fold(n: Int64, by: fn(Int64, Int64) -> Int64) -> Int64\n\
                   fn main() -> Int64 {\n    print(\"before\")\n    let xs = [1, 2]\n\
                   \x20   print(fold(3, (sum, i) -> sum + xs[i]))\n    return 0\n}\n";
    let says = "error: array index 2 out of bounds\n";
    for said in ends(&placed("rustlib-lent-trap", program), says) {
        assert_eq!(said, says);
    }
}

/// Each declaration that disagrees with the crate is refused at its line.
#[test]
fn rustc_holds_a_declaration_to_the_crate() {
    let Some(()) = clang() else { return };
    let rows = [
        ("half(x: Int32) -> Float32", "half(1)", "mismatched types"),
        (
            "nth(items: Array<Int64>, k: Int32) -> Option<Int64>",
            "nth([1], 0)",
            "expected `usize`, found `i32`",
        ),
        (
            "forever(text: String) -> Int64",
            "forever(\"\")",
            "does not live long enough",
        ),
        ("half() -> Float32", "half()", "takes 1 argument"),
        (
            "half(x: Float32) -> String",
            "half(1.0)",
            "the trait bound `String: From<f32>` is not satisfied",
        ),
        (
            "halved(x: Float32) -> Float32",
            "halved(1.0)",
            "cannot find function `halved`",
        ),
        (
            "trimmed(text: String) -> Option<String>",
            "trimmed(\"\")",
            "mismatched types",
        ),
        (
            "keep(by: fn(Int64) -> Int64) -> Int64",
            "keep(x -> x)",
            "`call` does not live long enough",
        ),
        (
            "apart(by: fn(Int64) -> Int64) -> Int64",
            "apart(x -> x)",
            "`*const FunctionOfTheProgram` cannot be ",
        ),
        (
            "fold(n: Int64, by: fn(Int64) -> Int64) -> Int64",
            "fold(1, x -> x)",
            "closure is expected to take 2 arguments, but it takes 1 argument",
        ),
        (
            "fold(n: Int64, by: fn(Int64, String) -> Int64) -> Int64",
            "fold(1, (x, y) -> x)",
            "the trait bound `i64: AsRef<str>` is not satisfied",
        ),
        (
            "check(n: Int32) -> Bool",
            "check(1)",
            "expected `bool`, found `Result<(), i32>`",
        ),
    ];
    for (sig, call, says) in rows {
        let program = format!(
            "// A line before it.\nextern \"kinds\" fn {sig}\n\
             fn main() -> Int64 {{\n    let r = {call}\n    return 0\n}}\n"
        );
        let (ok, _, err) = said("rustlib-declared", &program, &["run"]);
        assert!(!ok, "{sig} runs");
        assert!(
            err.contains(says) && err.contains("main.vyrn:2:"),
            "{sig}:\n{err}"
        );
    }
}

/// A record has the memory order of the crate's struct, and says so where it has not.
#[test]
fn rustc_holds_a_record_to_the_crate() {
    let Some(()) = clang() else { return };
    let rows = [
        ("x: Float32", "pattern does not mention field `y`"),
        ("x: Float32, y: Int32", "mismatched types"),
        ("y: Float32, x: Float32", "in another place"),
        ("x: Float32, y: Float32, z: Float32", "no field"),
    ];
    for (fields, says) in rows {
        let program = format!(
            "// A line before it.\nextern \"kinds\" type Point = {{ {fields} }}\n\
             extern \"kinds\" fn areaOf(points: Array<Point>) -> Float32\n\
             fn main() -> Int64 {{\n    let r = areaOf([])\n    return 0\n}}\n"
        );
        let (ok, _, err) = said("rustlib-record", &program, &["run"]);
        assert!(!ok, "{fields} runs");
        assert!(
            err.contains(says) && err.contains("main.vyrn:2:"),
            "{fields}:\n{err}"
        );
    }
}

/// What Rust returns has an owner, which ends it.
/// Another thread makes the call, so a value of one thread is refused at the line.
#[test]
fn rustc_keeps_a_value_of_one_thread_on_it() {
    let Some(()) = clang() else { return };
    let program = "extern \"waits\" type Local\n\
                   extern \"waits\" impl Local {\n    fn new(n: Int64) -> Local\n\
                   \x20   fn read(self) -> Int64 effects waits\n}\n\
                   fn main() -> Int64 {\n    let l = Local.new(1)\n    return await l.read()\n}\n";
    let (ok, _, err) = said("rustlib-local", program, &["run"]);
    assert!(!ok && err.contains("main.vyrn:4:"), "{err}");
    assert!(
        err.contains("cannot be shared between threads safely"),
        "{err}"
    );
}

#[test]
fn a_returned_value_without_an_owner_is_refused() {
    let Some(()) = clang() else { return };
    let program = "extern \"kinds\" type Tally\n\
                   extern \"kinds\" fn tallied(name: String) -> Tally\n\
                   fn main() -> Int64 {\n    let t = tallied(\"a\")\n    return 0\n}\n";
    let (ok, _, err) = said("rustlib-unowned", program, &["run"]);
    assert!(
        !ok && err.contains("nothing releases the `Tally` that Rust returns"),
        "{err}"
    );
}

/// A program may hold Rust of its own beside the TLS library, which is Rust too.
#[test]
#[ignore = "needs clang, wasm2c and simde"]
fn a_native_binary_holds_the_crate_and_tls() {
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
    let dir = scratch("rustlib-native");
    for (program, prints, by) in [
        ("main.vyrn", PRINTS, None),
        ("main.vyrn", PRINTS, Some("--clang")),
        ("waits.vyrn", WAITS, None),
        ("waits.vyrn", WAITS, Some("--clang")),
        ("tls.vyrn", "0\nno connection\n", None),
    ] {
        let exe = dir.join(program).with_extension("exe");
        let built = (vyrn().args(["build", program, "-o"]).arg(&exe).args(by))
            .env("VYRN_WASM2C", &w2c)
            .env("VYRN_SIMDE", &simde)
            .current_dir(project())
            .output()
            .expect("run vyrn build");
        assert!(built.status.success(), "{}", norm(&built.stderr));
        let out = std::process::Command::new(&exe).output().expect("run it");
        assert_eq!(norm(&out.stderr), "");
        assert_eq!(norm(&out.stdout), prints);
    }
}
