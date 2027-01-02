//! The checking libraries through the `vyrn` binary: `std/generator/hint-levels`
//! (configuration and waivers), `std/vyx/hints` (rules for `.vyx`
//! components) and `std/generator/vyrn-hints` (a rule for Vyrn code). None is a compiler feature. The last tests hold that: a hint
//! library outside `std`, over a format that is neither `.vyx` nor Vyrn, gets
//! the same configuration and waivers from the same two imports.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo_dir(rel: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
        .canonicalize()
        .unwrap();
    // Windows `canonicalize` returns a `\\?\` verbatim path, which the loader's
    // path joining cannot parse, so strip it.
    let s = p.to_string_lossy().replace('\\', "/");
    PathBuf::from(s.strip_prefix("//?/").unwrap_or(&s).to_string())
}

fn vyrn() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    c.env("VYRN_NO_GEN_CACHE", "1");
    c.env("VYRN_STD", repo_dir("std"));
    c.env_remove("VYRN_DENY_WARNINGS");
    c
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("vyrn_hints_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run_in(dir: &Path, cmd: &str, root: &str) -> Run {
    let out = vyrn()
        .arg(cmd)
        .arg(dir.join(root))
        .output()
        .expect("run vyrn");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        stderr: String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
    }
}

/// A widget with two faults a rule can prove: an `<img>` with no `alt` and no
/// intrinsic size, and a `@click` on a `<div>`.
const WIDGET: &str = r#"<script>
props { url: String, caption: String }
fn open() {}
</script>
<template>
<div class="card">
    <img :src="url"/>
    <div @click="open()">{{ caption }}</div>
</div>
</template>
"#;

/// The same widget with every fault fixed: the near miss for a whole build.
const CLEAN_WIDGET: &str = r#"<script>
props { url: String, caption: String }
fn open() {}
</script>
<template>
<div class="card">
    <img :src="url" alt="" width="320" height="180"/>
    <button @click="open()">{{ caption }}</button>
</div>
</template>
"#;

const APP: &str = r#"import { vyxHints } from "std/vyx/hints"
import * as hints from vyxHints("./widgets")

fn main() -> Int64 {
    print(hints.vyxHintsChecked())
    return 0
}
import { print } from "std/io"
"#;

const APP_CONFIGURED: &str = r#"import { vyxHints } from "std/vyx/hints"
import * as hints from vyxHints("./widgets", "", "./vyrn.json")

fn main() -> Int64 {
    print(hints.vyxHintsChecked())
    return 0
}
import { print } from "std/io"
"#;

/// A project: one widget, and the root that runs the checks over it.
fn project(tag: &str, widget: &str, app: &str, manifest: Option<&str>) -> PathBuf {
    let dir = scratch(tag);
    std::fs::create_dir_all(dir.join("widgets")).unwrap();
    std::fs::write(dir.join("widgets/Card.vyx"), widget).unwrap();
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    if let Some(m) = manifest {
        std::fs::write(dir.join("vyrn.json"), m).unwrap();
    }
    dir
}

#[test]
fn a_rule_reports_at_the_line_and_column_of_the_vyx_file() {
    let dir = project("anchor", WIDGET, APP, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!(
        r.code, 0,
        "advice rides a build that succeeded:\n{}",
        r.stderr
    );
    assert_eq!(r.stdout, "1\n", "the program ran, and said what it checked");
    // Line 7 holds the `<img>`, at column 5. The author
    // never sees the generated module, so a report must anchor in the `.vyx`.
    assert!(
        r.stderr
            .contains("widgets/Card.vyx:7:5: warning: a11y/img-alt:"),
        "anchored in the .vyx, at the tag:\n{}",
        r.stderr
    );
    assert!(
        r.stderr.contains("perf/img-size:") && r.stderr.contains("a11y/click-target:"),
        "every rule that fired is reported:\n{}",
        r.stderr
    );
}

#[test]
fn a_clean_component_earns_a_silent_build() {
    let dir = project("clean", CLEAN_WIDGET, APP, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(r.stdout, "1\n");
    assert_eq!(r.stderr, "", "nothing to say about correct markup");
}

#[test]
fn deny_warnings_is_how_a_project_refuses_them() {
    let dir = project("deny", WIDGET, APP, None);
    let out = vyrn()
        .arg("run")
        .arg(dir.join("app.vyrn"))
        .arg("--deny-warnings")
        .output()
        .expect("run vyrn");
    assert!(!out.status.success(), "refused");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "", "never ran");
}

#[test]
fn configuration_turns_a_rule_off_and_moves_another_to_error() {
    // A project changes the rules without editing the library. The config lives
    // in the manifest because the manifest ignores keys it does not know.
    let manifest = r#"{
  "hints": {
    "perf/img-size": "off",
    "a11y/click-target": "off",
    "a11y/img-alt": "error"
  }
}
"#;
    let dir = project("config", WIDGET, APP_CONFIGURED, Some(manifest));
    let r = run_in(&dir, "run", "app.vyrn");
    assert_ne!(r.code, 0, "the raised rule failed the build:\n{}", r.stderr);
    assert!(
        r.stderr.contains("widgets/Card.vyx:7:5: a11y/img-alt:"),
        "at error severity, with no marker:\n{}",
        r.stderr
    );
    assert!(
        !r.stderr.contains("perf/img-size") && !r.stderr.contains("a11y/click-target"),
        "the disabled rules said nothing:\n{}",
        r.stderr
    );
}

#[test]
fn a_broken_hints_config_is_a_refusal_not_a_silent_no_op() {
    // An unreadable policy is not the empty policy: each case would otherwise
    // report no problems over a project that never got checked.
    let cases = [
        (
            "trailing comma",
            "{\n  \"hints\": {\n    \"a11y/img-alt\": \"error\",\n  }\n}\n",
        ),
        (
            "unknown level",
            "{ \"hints\": { \"a11y/img-alt\": \"shout\" } }",
        ),
        ("wrong shape", "{ \"hints\": [\"a11y/img-alt\"] }"),
    ];
    for (what, manifest) in cases {
        let dir = project("badconfig", WIDGET, APP_CONFIGURED, Some(manifest));
        let r = run_in(&dir, "run", "app.vyrn");
        assert_ne!(r.code, 0, "{what} refused:\n{}", r.stderr);
        // Either reader may catch it: the CLI reads the same manifest for its
        // own keys and refuses a document that does not parse before the
        // generator runs.
        assert!(
            r.stderr.contains("is not a usable hints config")
                || r.stderr.contains("is not valid JSON"),
            "{what} says why:\n{}",
            r.stderr
        );
    }
    let dir = project("noconfig", WIDGET, APP_CONFIGURED, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_ne!(r.code, 0, "a missing config is refused:\n{}", r.stderr);
    assert!(
        r.stderr.contains("cannot read the hints config"),
        "{}",
        r.stderr
    );
}

/// A function with the chain `style/if-chain` finds, its first `if` at 2:5.
const CHAIN: &str = "fn size(n: Int64) -> Int64 {
    if n == 1 { return 10 }
    if n == 2 { return 20 }
    if n == 3 { return 30 }
    return 0
}
";

/// A project of one module under `code`, whose `app.vyrn` asks for the rule of
/// `std/generator/vyrn-hints` with the arguments `args`.
fn vyrn_project(tag: &str, code: &str, args: &str, manifest: &str) -> PathBuf {
    let dir = scratch(tag);
    std::fs::create_dir_all(dir.join("code/deep")).unwrap();
    std::fs::write(dir.join("code/deep/size.vyrn"), code).unwrap();
    std::fs::write(dir.join("vyrn.json"), manifest).unwrap();
    let app = format!(
        "import {{ vyrnHints }} from \"std/generator/vyrn-hints\"\n\
         import * as _hints from vyrnHints({args})\n"
    );
    std::fs::write(dir.join("app.vyrn"), app).unwrap();
    dir
}

#[test]
fn a_chain_is_reported_only_where_a_project_asks() {
    let dir = vyrn_project("chain", CHAIN, "\"./code\"", "{}");
    let r = run_in(&dir, "check", "app.vyrn");
    assert_eq!(r.code, 0, "a warning:\n{}", r.stderr);
    let want = "deep/size.vyrn:2:5: warning: style/if-chain: 3 branches compare `n`";
    assert!(r.stderr.contains(want), "{}", r.stderr);
    let r = run_in(&dir, "check", "code/deep/size.vyrn");
    assert_eq!((r.code, r.stderr.as_str()), (0, ""));
}

#[test]
fn a_project_sets_the_level_of_a_chain_and_waives_one() {
    let args = "\"./code\", \"./vyrn.json\"";
    let level = |l: &str| format!("{{ \"hints\": {{ \"style/if-chain\": \"{l}\" }} }}");
    let dir = vyrn_project("chainerror", CHAIN, args, &level("error"));
    let r = run_in(&dir, "check", "app.vyrn");
    assert_ne!(r.code, 0, "{}", r.stderr);
    assert!(r.stderr.contains("style/if-chain"), "{}", r.stderr);
    let dir = vyrn_project("chainoff", CHAIN, args, &level("off"));
    let r = run_in(&dir, "check", "app.vyrn");
    assert_eq!((r.code, r.stderr.as_str()), (0, ""));
    let waived = CHAIN.replacen(
        "    if",
        "    // vyrn-ignore style/if-chain: why\n    if",
        1,
    );
    let dir = vyrn_project("chainwaived", &waived, args, &level("error"));
    let r = run_in(&dir, "check", "app.vyrn");
    assert_eq!((r.code, r.stderr.as_str()), (0, ""));
    // No advice on half a file: its own check says what is wrong.
    let dir = vyrn_project(
        "chainbroken",
        &format!("{CHAIN}fn ("),
        args,
        &level("error"),
    );
    let r = run_in(&dir, "check", "app.vyrn");
    assert_eq!((r.code, r.stderr.as_str()), (0, ""));
    let dir = vyrn_project("chainconfig", CHAIN, "\"./code\", \"./none.json\"", "{}");
    let r = run_in(&dir, "check", "app.vyrn");
    assert_ne!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stderr.contains("cannot read the hints config"),
        "{}",
        r.stderr
    );
}

/// `hints.vyrn` at the root asks for the rule over std, the examples and the site.
#[test]
fn this_repository_has_no_finding_of_its_own_rules() {
    let out = vyrn()
        .args(["check", "--deny-warnings", "hints.vyrn"])
        .current_dir(repo_dir("."))
        .output()
        .expect("run vyrn");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.is_empty(), "{said}");
}

#[test]
fn an_inline_handler_fails_the_build_with_no_flag() {
    // The one rule that judges the output broken, not improvable: the template
    // spells this `@click`, and `onclick` needs `script-src 'unsafe-inline'`.
    let widget = "<script>\nprops { caption: String }\n</script>\n\n<template>\n<div onclick=\"open()\">{{ caption }}</div>\n</template>\n";
    let dir = project("inline", widget, APP, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_ne!(r.code, 0, "refused:\n{}", r.stderr);
    assert_eq!(r.stdout, "", "the program never ran");
    assert!(
        r.stderr
            .contains("widgets/Card.vyx:6:15: sec/inline-handler:"),
        "in the library's own words, at the attribute:\n{}",
        r.stderr
    );
}

#[test]
fn a_waiver_in_the_component_drops_one_report_and_only_that_one() {
    let widget = "<script>\nprops { body: String, other: String }\n</script>\n\n<template>\n<div>\n    <!-- vyrn-ignore a11y/tabindex-positive: the tour sets the order -->\n    <p tabindex=\"2\">{{ body }}</p>\n    <p tabindex=\"3\">{{ other }}</p>\n</div>\n</template>\n";
    let dir = project("waiver", widget, APP, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        !r.stderr.contains("Card.vyx:8:"),
        "the waived line says nothing:\n{}",
        r.stderr
    );
    assert!(
        r.stderr.contains("Card.vyx:9:") && r.stderr.contains("a11y/tabindex-positive:"),
        "the next one still does:\n{}",
        r.stderr
    );
}

#[test]
fn a_template_of_4000_elements_stays_in_the_step_budget() {
    // A walk that counts the lines from the start for each element runs out of steps.
    let rows = "<p class=\"a\" title=\"b\">x</p>\n".repeat(4000);
    let widget = format!("<template>\n<div>\n{rows}</div>\n</template>\n");
    let dir = project("long", &widget, APP, None);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!((r.code, r.stdout.as_str()), (0, "1\n"), "{}", r.stderr);
}

#[test]
fn files_that_each_call_the_next_one_twice_stay_in_the_step_budget() {
    let dir = project(
        "chain",
        "<template><div><C0/></div></template>\n",
        APP,
        None,
    );
    for i in 0..24 {
        let next = i + 1;
        let markup = format!("<template><div><C{next}/><C{next}/></div></template>\n");
        std::fs::write(dir.join(format!("widgets/C{i}.vyx")), markup).unwrap();
    }
    std::fs::write(
        dir.join("widgets/C24.vyx"),
        "<template><p>x</p></template>\n",
    )
    .unwrap();
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!((r.code, r.stdout.as_str()), (0, "26\n"), "{}", r.stderr);
}

/// A third-party hint library for a format `std` does not know. It imports
/// `std/generator/diagnostics` and `std/generator/hint-levels` and nothing else `std/vyx/hints` imports.
const SQL_HINTS: &str = r#"import { reportHere, Severity, Warning, Error } from "std/generator/diagnostics"
import { Finding, noPolicy, policyOf, reports, HintPolicy } from "std/generator/hint-levels"

/// A parsed policy, or the refusal that explains why there is none.
type SqlPolicy = { policy: HintPolicy, err: String }

/// `sqlHints(path, config)` — two rules over a `.sql` file, one per line.
export gen fn sqlHints(path: String, config: String) -> Code {
    let src = match readFile(path) {
        Ok(t) => t,
        Err(e) => "",
    }
    let cfgText = match readFile(config) {
        Ok(t) => t,
        Err(e) => "",
    }
    let cfg = match policyOf(cfgText, "sqlHints") {
        Ok(v) => SqlPolicy { policy: v, err: "" },
        Err(e) => SqlPolicy { policy: noPolicy(), err: e.copy() },
    }
    if cfg.err != "" {
        return reportHere(Error, "sql-hints: `\{config}` is not a usable config — \{cfg.err}")
    }
    let mut found: Array<Finding> = []
    let mut line = 1
    let mut start = 0
    let mut i = 0
    let n = src.byteLength
    while i <= n {
        // A line ends at a newline, or at the end of a file that does not end
        // with one. The empty run after a trailing newline is not a line.
        if (i == n && i > start) || (i < n && src[i] == '\n') {
            let text = sqlSlice(src, start, i).toLower()
            if text.contains("select *") {
                found.push(Finding { code: "sql/select-star", dflt: Warning, line: line, col: 1,
                    message: "`SELECT *` ships every column, including the ones added later" })
            }
            if text.contains("delete from") && text.contains("where") == false {
                found.push(Finding { code: "sql/unbounded-delete", dflt: Error, line: line, col: 1,
                    message: "`DELETE` with no `WHERE` empties the table" })
            }
            line = line + 1
            start = i + 1
        }
        i = i + 1
    }
    let checked = line - 1
    return reports(cfg.policy, src, path, found) + vyrn"export fn sqlChecked() -> Int64 { return \{checked} }"
}

fn sqlSlice(s: String, from: Int64, to: Int64) -> String {
    return match s.slice(from, to) {
        Ok(v) => v,
        Err(e) => "",
    }
}
import { readFile } from "std/files"
"#;

const SQL_APP: &str = r#"import { sqlHints } from "./sql_hints"
import { sqlChecked } from sqlHints("./schema.sql", "./vyrn.json")

fn main() -> Int64 {
    print(sqlChecked())
    return 0
}
import { print } from "std/io"
"#;

fn sql_project(tag: &str, sql: &str, manifest: &str) -> PathBuf {
    let dir = scratch(tag);
    std::fs::write(dir.join("sql_hints.vyrn"), SQL_HINTS).unwrap();
    std::fs::write(dir.join("schema.sql"), sql).unwrap();
    std::fs::write(dir.join("app.vyrn"), SQL_APP).unwrap();
    std::fs::write(dir.join("vyrn.json"), manifest).unwrap();
    dir
}

#[test]
fn a_third_party_hint_library_needs_nothing_std_has() {
    // A warning anchored in a file that is neither Vyrn nor `.vyx`, at the line
    // the library computed.
    let advised = sql_project("thirdparty", "select 1\nselect * from books\n", "{}");
    let r = run_in(&advised, "run", "app.vyrn");
    assert_eq!(r.code, 0, "advice rides the build:\n{}", r.stderr);
    assert_eq!(r.stdout, "2\n");
    assert!(
        r.stderr
            .contains("schema.sql:2:1: warning: sql/select-star:"),
        "{}",
        r.stderr
    );

    // An error-severity rule refuses with no flag. A failing load carries no
    // advice, so this is a second project.
    let refused = sql_project("thirdparty_err", "delete from books\n", "{}");
    let r = run_in(&refused, "run", "app.vyrn");
    assert_ne!(r.code, 0, "its error-severity rule bit:\n{}", r.stderr);
    assert_eq!(r.stdout, "", "the program never ran");
    assert!(
        r.stderr
            .contains("schema.sql:1:1: sql/unbounded-delete: `DELETE` with no `WHERE`"),
        "in its own words:\n{}",
        r.stderr
    );
}

#[test]
fn a_third_party_library_gets_the_same_configuration_and_waivers() {
    // Its own manifest key, so two hint libraries do not collide. The waiver
    // rides a `--` SQL comment; `std/generator/hint-levels` does not know SQL has comments.
    let sql = "-- vyrn-ignore sql/select-star\nselect * from books\nselect * from tags\n";
    let manifest = "{ \"sqlHints\": { \"sql/unbounded-delete\": \"off\" } }";
    let dir = sql_project("thirdparty_cfg", sql, manifest);
    let r = run_in(&dir, "run", "app.vyrn");
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert_eq!(r.stdout, "3\n");
    assert!(
        !r.stderr.contains("schema.sql:2:"),
        "the waived line says nothing:\n{}",
        r.stderr
    );
    assert!(
        r.stderr
            .contains("schema.sql:3:1: warning: sql/select-star:"),
        "the next one still does:\n{}",
        r.stderr
    );

    // Its config is refused on the same terms as `std/vyx/hints`'s.
    let bad = sql_project(
        "thirdparty_bad",
        "select 1\n",
        "{ \"sqlHints\": { \"sql/select-star\": \"loud\" } }",
    );
    let r = run_in(&bad, "run", "app.vyrn");
    assert_ne!(r.code, 0, "refused:\n{}", r.stderr);
    assert!(r.stderr.contains("is not a usable config"), "{}", r.stderr);
}
