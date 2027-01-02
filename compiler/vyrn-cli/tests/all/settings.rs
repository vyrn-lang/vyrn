//! Build settings: what `--set` and `vyrn.json` give an `export setting`, and what a
//! constant leaves out of the program.

use std::path::Path;
use std::process::Command;

use crate::common;
use common::scratch;

const LOGS: &str = r#"
import { logger, setLogging, Trace, Stderr } from "std/log"
import { print } from "std/io"

let mut calls = 0

fn next() -> Int64 {
    calls = calls + 1
    return calls
}

fn main() -> Int64 {
    let before = setLogging(Trace, Stderr)
    let log = logger("api")
    let mut i = 0
    while i < 2 {
        log.debug("row \{i} of \{i + 1}")
        i = i + 1
    }
    log.debug("next \{next()}")
    log.warn("warned")
    print(calls)
    return 0
}
"#;

/// Runs `vyrn` in `dir`; gives whether it succeeded, its stdout and its stderr.
fn vyrn(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = (Command::new(env!("CARGO_BIN_EXE_vyrn")).current_dir(dir))
        .args(args)
        .output()
        .expect("vyrn runs");
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

fn module(dir: &Path, set: &[&str]) -> Vec<u8> {
    let mut args = vec!["build", "app.vyrn", "--target", "wasm", "-o", "app.wasm"];
    args.extend(set);
    let (ok, _, err) = vyrn(dir, &args);
    assert!(ok, "{err}");
    std::fs::read(dir.join("app.wasm")).unwrap()
}

fn holds(module: &[u8], text: &str) -> bool {
    module.windows(text.len()).any(|w| w == text.as_bytes())
}

/// The calls below `lowest` and their text are absent, and a call inside a text that changes
/// something is still made.
#[test]
fn a_level_below_the_setting_is_not_in_the_program() {
    let dir = scratch("settings-log");
    std::fs::write(dir.join("app.vyrn"), LOGS).unwrap();
    let warned = "[WARN] api: warned\n";
    let all =
        format!("[DEBUG] api: row 0 of 1\n[DEBUG] api: row 1 of 2\n[DEBUG] api: next 1\n{warned}");
    let set = ["--set", "std/log.lowest=Warn"];
    assert_eq!(vyrn(&dir, &["run", "app.vyrn"]), (true, "1\n".into(), all));
    assert_eq!(
        vyrn(&dir, &["run", set[0], set[1], "app.vyrn"]),
        (true, "1\n".into(), warned.into())
    );
    let (whole, less) = (module(&dir, &[]), module(&dir, &set));
    for text in ["row ", "next "] {
        assert!(holds(&whole, text), "{text}");
        assert!(!holds(&less, text), "{text}");
    }
    assert!(less.len() < whole.len(), "{} {}", less.len(), whole.len());
}

/// A text whose making can stop the program is still made, so a setting never turns a trap
/// into a result.
#[test]
fn a_text_that_can_stop_the_program_is_still_made() {
    let dir = scratch("settings-trap");
    let src = r#"
import { logger } from "std/log"

fn main() -> Int64 {
    let xs = [1, 2, 3]
    let mut i = 0
    while i < 4 {
        logger("a").debug("x \{xs[i]}")
        i = i + 1
    }
    return 0
}
"#;
    std::fs::write(dir.join("app.vyrn"), src).unwrap();
    for set in ["Trace", "Error"] {
        let set = format!("std/log.lowest={set}");
        let (ok, _, err) = vyrn(&dir, &["run", "--set", &set, "app.vyrn"]);
        assert!(!ok && err.contains("out of bounds"), "{set}: {err}");
    }
}

/// `settings` count for every command, `build.settings` over them for `vyrn build`, and
/// `--set` over both. A dependency's own `vyrn.json` counts for nothing.
#[test]
fn the_manifest_gives_settings_and_the_command_line_wins() {
    let dir = scratch("settings-manifest");
    std::fs::create_dir_all(dir.join("libs")).unwrap();
    std::fs::write(
        dir.join("libs/pages.vyrn"),
        "export setting size: UInt8 = 20\n\nexport fn pageSize() -> UInt8 {\n    return size\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("libs/vyrn.json"),
        r#"{ "settings": { "pages.size": 3 } }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("app.vyrn"),
        "import { pageSize } from \"./libs/pages\"\nimport { print } from \"std/io\"\n\n\
         fn main() -> Int64 {\n    print(\"size \\{pageSize()}.\")\n    return 0\n}\n",
    )
    .unwrap();
    let said = |args: &[&str]| vyrn(&dir, args);
    let is = |n: u8| (true, format!("size {n}.\n"), String::new());
    assert_eq!(said(&["run", "app.vyrn"]), is(20));
    let manifest = |text: &str| std::fs::write(dir.join("vyrn.json"), text).unwrap();
    manifest(
        r#"{ "settings": { "libs/pages.size": 30 }, "build": { "settings": { "libs/pages.size": 40 } } }"#,
    );
    assert_eq!(said(&["run", "app.vyrn"]), is(30));
    let set = ["--set", "./libs/pages.size=50"];
    assert_eq!(said(&["run", set[0], set[1], "app.vyrn"]), is(50));
    let built = [module(&dir, &[]), module(&dir, &set)];
    manifest(r#"{ "settings": { "libs/pages.size": 40 } }"#);
    assert_eq!(built[0], module(&dir, &[]));
    assert_ne!(built[0], built[1]);
    manifest(r#"{ "build": { "sets": {} } }"#);
    let (ok, _, err) = said(&["run", "app.vyrn"]);
    assert!(!ok && err.contains("build.sets"), "{err}");
}

#[test]
fn a_setting_that_does_not_exist_or_a_value_it_does_not_hold_is_refused() {
    let dir = scratch("settings-refused");
    std::fs::write(dir.join("app.vyrn"), LOGS).unwrap();
    std::fs::write(dir.join("n.vyrn"), "export setting n: Int64 = 1\n").unwrap();
    for (set, says) in [
        (
            "std/log.lowest=Loud",
            "`std/log.lowest` is one of `Trace`, `Debug`, `Info`, `Warn`, `Error`, not `Loud`",
        ),
        (
            "std/log.low=Warn",
            "`std/log` has no setting `low`, only `lowest`",
        ),
        (
            "std/io.x=1",
            "`std/io` declares no setting, so `std/io.x` sets nothing",
        ),
        (
            "std/lgo.lowest=Warn",
            "no module `std/lgo` for the setting `std/lgo.lowest`",
        ),
        (
            "std/gpu/spirv.nativeFloat=1",
            "`std/gpu/spirv.nativeFloat` is `true` or `false`, not `1`",
        ),
        ("./n.n=+5", "`./n.n` is an integer, not `+5`"),
        (
            "lowest",
            "--set takes a setting and its value, such as `std/log.lowest=Warn`",
        ),
    ] {
        let (ok, _, err) = vyrn(&dir, &["check", "app.vyrn", "--set", set]);
        assert!(!ok && err.starts_with(&format!("error: {says}")), "{err}");
    }
}

/// A constant that arithmetic or a float makes decides nothing at build time, so each result
/// is the one the type gives at run time.
#[test]
fn a_condition_is_decided_as_it_runs() {
    let dir = scratch("settings-decide");
    let src = r#"
import { print } from "std/io"

export setting many: UInt8 = 200

let half: Float32 = 0.1

fn over(n: UInt8) -> Bool {
    return n + 100 > 250
}

fn small(n: Int8) -> Bool {
    return n < 0
}

fn main() -> Int64 {
    if over(many) { print("wrong: 200 + 100 wraps") }
    if many + 100 > 250 { print("wrong: wraps here too") }
    if half < 0.100000001 { print("wrong: one Float32") }
    if !small(-128) { print("wrong: negative") }
    let many = 1
    if many > 100 { print("wrong: the local") }
    if small(-1) && true { print("right") }
    return 0
}
"#;
    std::fs::write(dir.join("app.vyrn"), src).unwrap();
    assert_eq!(vyrn(&dir, &["run", "app.vyrn"]).1, "right\n");
}

/// A condition is decided by what the checker resolved: the value a local holds, a type's
/// own `Eq` and `Ord`, and the check of a parameter's rule.
#[test]
fn a_condition_is_decided_by_what_its_names_resolve_to() {
    let dir = scratch("settings-resolved");
    let head = "import { print } from \"std/io\"\n\nexport setting level: Int64 = 3\n\n";
    let run = |src: &str| {
        std::fs::write(dir.join("app.vyrn"), format!("{head}{src}")).unwrap();
        vyrn(&dir, &["run", "app.vyrn"])
    };
    let (ok, out, err) = run(r#"
fn rank(n: Int64) -> Bool { return false }

fn go(rank: fn(Int64) -> Bool) {
    if rank(level) { print("passed") }
}

type R = Int64 where value > 0

impl Eq for R {
    fn eq(self, other: R) -> Bool { return false }
}

impl Ord for R {
    fn less(self, other: R) -> Bool { return true }
}

let a: R = 3

fn main() -> Int64 {
    go(n -> n == 3)
    if a == a { print("wrong: its own Eq") }
    if a < a { print("its own Ord") }
    let mut n = level
    let mut turns = 0
    while turns < 2 {
        if n == 3 { print("first") }
        n = 4
        turns = turns + 1
    }
    if n == 3 { print("wrong: the loop changed it") }
    if level == 3 && turns == 2 { print("both") }
    return 0
}
"#);
    assert!(ok, "{err}");
    assert_eq!(out, "passed\nits own Ord\nfirst\nboth\n");
    let (ok, _, err) = run(r#"
type P = Int64 where value > 10

fn yes(n: P) -> Bool { return true }

fn main() -> Int64 {
    let n = level
    if yes(n) { print("wrong: no check") }
    return 0
}
"#);
    assert!(!ok && err.contains("validation failed for `P`"), "{err}");
}

/// A parameter that every call gives one constant is that constant, so the other branch is
/// not in the module. Each way that a second value can arrive keeps it.
#[test]
fn a_parameter_every_call_gives_one_constant_is_decided() {
    let dir = scratch("settings-constant-args");
    let text = r#"import { print } from "std/io"

fn text(n: Int64, form: String) -> String {
    if form == "a" {
        return "\{n}a"
    }
    return "the other form \{n}"
}
"#;
    let say = r#"
fn say(n: Int64, form: String = "a") {
    print(text(n, form))
}
"#;
    let through = r#"
fn through(n: Int64, form: String) -> String {
    if n > 2 {
        return through(n - 1, form)
    }
    return text(n, form)
}
"#;
    let down = r#"
fn down(n: Int64, form: String) -> String {
    if n > 0 {
        return down(n - 1, form + "b")
    }
    return text(n, form)
}
"#;
    let same = r#"
fn same<T: Show>(n: T, form: String) -> String {
    if form == "a" {
        return "\{n}a"
    }
    return "the other form \{n}"
}
"#;
    // Whether the other branch stays, the functions beside `text`, the program, what it prints.
    let cases = [
        (false, say, "say(1)\nsay(2)", "1a\n2a\n"),
        (false, through, "print(through(3, \"a\"))", "2a\n"),
        (
            true,
            say,
            "say(1)\nsay(2, form: \"b\")",
            "1a\nthe other form 2\n",
        ),
        (
            true,
            "",
            "let mut f = \"a\"\nf = \"b\"\nprint(text(3, f))",
            "the other form 3\n",
        ),
        (
            true,
            "",
            "let f = text\nprint(f(4, \"b\"))\nprint(text(1, \"a\"))",
            "the other form 4\n1a\n",
        ),
        (
            true,
            "",
            "print([1].map(n -> text(n, \"a\" + \"b\"))[0])",
            "the other form 1\n",
        ),
        (true, down, "print(down(2, \"a\"))", "the other form 0\n"),
        (
            true,
            same,
            "print(same(5, \"b\"))\nprint(same(true, \"a\"))",
            "the other form 5\ntruea\n",
        ),
    ];
    for (kept, beside, body, says) in cases {
        let src = format!("{text}{beside}\nfn main() -> Int64 {{\n{body}\nreturn 0\n}}\n");
        std::fs::write(dir.join("app.vyrn"), src).unwrap();
        assert_eq!(
            vyrn(&dir, &["run", "app.vyrn"]),
            (true, says.into(), String::new()),
            "{body}"
        );
        assert_eq!(holds(&module(&dir, &[]), "the other form"), kept, "{body}");
    }
}

/// A `match` over the words of a union leaves with the word no call gives.
#[test]
fn a_match_over_a_constant_word_keeps_one_arm() {
    let dir = scratch("settings-constant-word");
    let src = |call: &str| {
        format!(
            r#"import {{ print }} from "std/io"

type Form = "short" | "long"

fn told(n: Int64, form: Form = "short") -> String {{
    return match form {{
        "short" => "\{{n}}",
        "long" => "the number \{{n}}",
    }}
}}

fn main() -> Int64 {{
    print({call})
    return 0
}}
"#
        )
    };
    for (call, kept, says) in [
        ("told(1)", false, "1\n"),
        ("told(1, form: \"long\")", true, "the number 1\n"),
    ] {
        std::fs::write(dir.join("app.vyrn"), src(call)).unwrap();
        assert_eq!(
            vyrn(&dir, &["run", "app.vyrn"]),
            (true, says.into(), String::new())
        );
        assert_eq!(holds(&module(&dir, &[]), "the number"), kept, "{call}");
    }
}
