//! The `std/web/utility-css` theme utility-class generator, through the `vyrn`
//! binary. The generator cache is disabled so a stale entry never masks a
//! regression.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap()
}

fn vyrn() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    c.env("VYRN_NO_GEN_CACHE", "1");
    c
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_tw_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
}

/// A small, valid theme covering every axis.
const GOOD_THEME: &str = r##"{
  "colors":  { "brand": { "500": "#4f46e5", "600": "#4338ca" }, "white": "#ffffff" },
  "spacing": { "1": "0.25rem", "2": "0.5rem" },
  "radius":  { "DEFAULT": "0.5rem" },
  "fontSize": { "base": "1rem" },
  "breakpoints": { "md": "768px" }
}"##;

#[test]
fn emit_gen_shows_the_synthesized_theme_module() {
    let demo = repo_file("examples/twdemo.vyrn");
    let out = vyrn()
        .arg("emit-gen")
        .arg(&demo)
        .output()
        .expect("emit-gen");
    assert!(
        out.status.success(),
        "emit-gen failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let src = String::from_utf8_lossy(&out.stdout);

    assert!(
        src.contains("import { Attr, Cls } from \"std/html\""),
        "html import:\n{}",
        &src[..src.len().min(400)]
    );

    // UtilityClass factors the bounded prefixes over the base-class alternation.
    assert!(
        src.contains("export type UtilityClass = String where value =~ \"((md:)?(hover:|focus:)?("),
        "UtilityClass finite type header not found"
    );
    // UtilityClasses: single classes with whitespace between them, or none.
    assert!(
        src.contains("export type UtilityClasses = String where value =~ \"("),
        "UtilityClasses type"
    );
    assert!(
        src.contains(")([ \\t\\r\\n]+("),
        "UtilityClasses sequence loop"
    );

    // In family order.
    assert!(src.contains("bg-brand-500|"), "colour class");
    assert!(src.contains("|p-1|p-2|"), "spacing class");
    assert!(src.contains("|rounded|"), "radius class");
    assert!(src.contains("|flex|"), "static utility");

    // `.copy()`, because the `Attr` this builds holds `c` and outlives the call.
    assert!(
        src.contains("export fn cls(c: UtilityClasses) -> Attr {\n    return Cls(c.copy())"),
        "cls bridge"
    );
    assert!(src.contains("export fn css() -> String"), "css()");
    // `css()` is a baked constant carrying real rules.
    assert!(
        src.contains(".bg-brand-500 {background-color:#4f46e5}"),
        "base rule baked"
    );
    assert!(
        src.contains("@media (min-width:768px) {"),
        "media block baked"
    );
}

#[test]
fn a_typoed_class_literal_fails_check() {
    let dir = scratch("typo");
    write(&dir.join("theme.json"), GOOD_THEME);
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         import { Attr, Cls } from \"std/html\"\n\
         fn main() -> Int64 {\n\
         let c: Attr = theme.cls(\"px-2 bg-brnd-500\")\n\
         return 0\n\
         }\n",
    );
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("check");
    assert!(
        !out.status.success(),
        "a typo'd class literal must fail `vyrn check`"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("does not satisfy `UtilityClasses`"),
        "expected the UtilityClasses validation diagnostic, got:\n{err}"
    );
    assert!(
        err.contains("bg-brnd-500"),
        "diagnostic should quote the bad literal:\n{err}"
    );
}

#[test]
fn a_valid_class_literal_checks_clean() {
    let dir = scratch("good");
    write(&dir.join("theme.json"), GOOD_THEME);
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         import { Attr, Cls } from \"std/html\"\n\
         fn main() -> Int64 {\n\
         let c: Attr = theme.cls(\"px-2 rounded bg-brand-500 md:hover:bg-brand-600\")\n\
         return 0\n\
         }\n",
    );
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("check");
    assert!(
        out.status.success(),
        "a valid multi-token literal (incl. an md:hover: variant) must check clean:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A list of classes is what a `class` attribute can hold: none, and any whitespace
/// between two.
#[test]
fn a_class_list_may_be_empty_or_stand_on_several_lines() {
    let dir = scratch("lists");
    write(&dir.join("theme.json"), GOOD_THEME);
    write(
        &dir.join("app.vyrn"),
        r#"import { utilityCss } from "std/web/utility-css"
import * as theme from utilityCss("./theme.json")
import { el, toHtmlString } from "std/html"
import { print } from "std/io"
fn list(on: Bool) -> String {
    return if on { "p-2 " + "md:p-1" } else { "" }
}
fn main() -> Int64 {
    print(toHtmlString(el("a", [theme.cls(list(false))], [])))
    print(toHtmlString(el("b", [theme.cls(" p-1\n\t p-2 ")], [])))
    print(toHtmlString(el("i", [theme.cls(list(true))], [])))
    return 0
}
"#,
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "<a class=\"\"></a>\n<b class=\" p-1\n\t p-2 \"></b>\n<i class=\"p-2 md:p-1\"></i>\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn an_unknown_theme_key_fails_generation() {
    let dir = scratch("unknownkey");
    write(
        &dir.join("theme.json"),
        "{ \"shadows\": { \"lg\": \"0 1px 2px\" } }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "an unknown theme key must fail to load"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("top-level key `shadows`, which names no utility family"),
        "unknown-key diagnostic:\n{err}"
    );
}

#[test]
fn a_non_string_leaf_fails_generation() {
    let dir = scratch("badleaf");
    write(&dir.join("theme.json"), "{ \"spacing\": { \"2\": 8 } }");
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(!out.status.success(), "a non-string leaf must fail to load");
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("is not a usable theme"),
        "parse-error diagnostic:\n{err}"
    );
}

#[test]
fn an_unsafe_class_name_fails_generation() {
    let dir = scratch("unsafe");
    // An uppercase colour name yields `bg-Brand-500`, not `[a-z][a-z0-9-]*`.
    write(
        &dir.join("theme.json"),
        "{ \"colors\": { \"Brand\": { \"500\": \"#abc\" } } }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "an unsafe class name must fail to load"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("which is not a CSS-safe class name"),
        "unsafe-name diagnostic:\n{err}"
    );
}

#[test]
fn demo_tests_run_green() {
    let demo = repo_file("examples/twdemo.vyrn");
    let out = vyrn().arg("test").arg(&demo).output().expect("vyrn test");
    let combined =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "demo tests failed:\n{combined}");
    assert!(
        combined.contains("3 passed, 0 failed"),
        "expected 3 green tests:\n{combined}"
    );
}

#[test]
fn a_forging_breakpoint_key_fails_generation() {
    let dir = scratch("bpforge");
    // `ev|xhack` would inject `(ev|xhack:)?` into the token regex and let a
    // forged class like `evbg-white` match.
    write(
        &dir.join("theme.json"),
        "{ \"colors\": { \"white\": \"#fff\" }, \"breakpoints\": { \"ev|xhack\": \"1px\" } }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         import { Attr, Cls } from \"std/html\"\n\
         fn main() -> Int64 {\n\
         let c: Attr = theme.cls(\"evbg-white\")\n\
         return 0\n\
         }\n",
    );
    let out = vyrn()
        .arg("check")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("check");
    assert!(
        !out.status.success(),
        "a forging breakpoint key must fail generation (was: `evbg-white` compiled)"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("breakpoint `ev|xhack` is not a CSS-safe class name"),
        "breakpoint diagnostic naming the key:\n{err}"
    );
}

#[test]
fn a_css_injecting_value_fails_generation() {
    let dir = scratch("cssinject");
    // `}...{` would break out of its rule and inject a block into the stylesheet.
    write(
        &dir.join("theme.json"),
        "{ \"colors\": { \"evil\": \"red} body{display:none\" } }",
    );
    write(
        &dir.join("app.vyrn"),
        "import { utilityCss } from \"std/web/utility-css\"\n\
         import * as theme from utilityCss(\"./theme.json\")\n\
         fn main() -> Int64 { return 0 }\n",
    );
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .output()
        .expect("run");
    assert!(
        !out.status.success(),
        "a CSS-injecting leaf value must fail generation"
    );
    let err =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    assert!(
        err.contains("theme key `colors.evil` has the value"),
        "value diagnostic naming the key:\n{err}"
    );
}
