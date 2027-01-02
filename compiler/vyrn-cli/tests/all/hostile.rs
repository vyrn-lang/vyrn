//! Text from a stranger costs a reader of `std` time in proportion to its length.

use crate::common;
use std::process::Command;

/// Fails if four times the text takes one of `shapes` more than eight times as long: linear
/// work takes four times as long and quadratic work sixteen. Each of `shapes` is a name and
/// the expression of its text of size `n`. `read` is what runs on `text`, and gives the size
/// of its answer. The best of five runs counts, and a loaded machine slows both sizes.
fn grows_with_its_text(name: &str, imports: &str, shapes: &[(&str, &str)], read: &str) {
    let names: Vec<String> = shapes.iter().map(|(s, _)| format!("\"{s}\"")).collect();
    let arms: String = shapes
        .iter()
        .map(|(s, text)| format!("        \"{s}\" => {text},\n"))
        .collect();
    let src = format!(
        r#"import {{ print }} from "std/io"
import {{ monotonic }} from "std/time"
import {{ Duration }} from "std/time/duration"
{imports}

fn textOf(shape: String, n: Int64) -> String {{
    return match shape {{
{arms}        _ => "",
    }}
}}

fn best(shape: String, n: Int64) -> Duration {{
    let text = textOf(shape, n)
    let mut least = Duration.hours(1)
    for _ in 0..5 {{
        let from = monotonic()
        let size = {read}
        let took = monotonic() - from
        if size == 0 {{
            print("\{{shape}}: nothing read")
        }}
        least = if took < least {{ took }} else {{ least }}
    }}
    return least
}}

fn main() -> Int64 {{
    for shape in [{}] {{
        let small = best(shape, 50000)
        let big = best(shape, 200000)
        if big > small * 8 {{
            print("\{{shape}}: \{{small}}, then \{{big}} for four times the text")
        }}
    }}
    return 0
}}
"#,
        names.join(", ")
    );
    let dir = common::scratch(name);
    let file = dir.join("grows.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let said = String::from_utf8_lossy(&out.stdout);
    let errs = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{errs}");
    assert_eq!(said, "", "these grow faster than their text");
}

#[test]
fn markdown_of_marks_and_images() {
    grows_with_its_text(
        "hostile-markdown",
        r#"import { markdownHtml, plainLook } from "std/markdown""#,
        &[
            ("stars", r#""*".repeat(n) + "a" + "*".repeat(n)"#),
            ("underscores", r#""_".repeat(n) + "a" + "_".repeat(n)"#),
            (
                "images in images",
                r#""![".repeat(n / 4) + "a".repeat(n) + "](u)".repeat(n / 4)"#,
            ),
            (
                "links after open images",
                r#""![".repeat(n / 2) + "[a](b)".repeat(n / 6)"#,
            ),
        ],
        "markdownHtml(text, plainLook()).byteLength",
    );
}

#[test]
fn a_tree_of_files_of_long_paths() {
    grows_with_its_text(
        "hostile-tree",
        r#"import { patchTree } from "std/codekit"
import { patchFiles } from "std/text/diff""#,
        &[
            (
                "one path",
                r#""--- /dev/null\n+++ b/" + "a/".repeat(n / 2) + "x\n@@ -0,0 +1 @@\n+q\n""#,
            ),
            (
                "many paths",
                r#""--- /dev/null\n+++ b/a/x\n@@ -0,0 +1 @@\n+q\n".repeat(n / 40)"#,
            ),
        ],
        "patchTree(patchFiles(text)).length",
    );
}

#[test]
fn cookies_of_marks_and_spaces() {
    grows_with_its_text(
        "hostile-cookies",
        r#"import { Request } from "std/http"
import { cookies } from "std/web/cookies"

fn sent(line: String) -> Request {
    return Request { method: "GET", path: "/", query: "", headers: ["cookie": line.copy()], body: [] }
}"#,
        &[
            ("semicolons", r#""a=1" + ";".repeat(n)"#),
            ("one name again and again", r#""a=;".repeat(n / 3)"#),
            ("spaces", r#""a" + " ".repeat(n) + "=1""#),
        ],
        "cookies(sent(text)).length",
    );
}

#[test]
fn csrf_tokens_of_any_length() {
    grows_with_its_text(
        "hostile-csrf",
        r#"import { CsrfKey, csrfValid } from "std/web/csrf"

fn refused(text: String) -> Int64 {
    let key: CsrfKey = Array.filled(32, UInt8(1))
    return if csrfValid(key, "ann", text) { 0 } else { 1 }
}"#,
        &[("digits", r#""A".repeat(n)"#)],
        "refused(text)",
    );
}

#[test]
fn a_stored_password_of_any_text() {
    grows_with_its_text(
        "hostile-password",
        r#"import { hashCost, needsRehash } from "std/password""#,
        &[
            ("parts", r#""$".repeat(n)"#),
            ("settings", r#""$argon2id$v=19$" + ",".repeat(n) + "$a$b""#),
            (
                "digits",
                r#""$argon2id$v=19$m=" + "0".repeat(n) + "64,t=1,p=1$a$b""#,
            ),
            (
                "salt and hash",
                r#""$argon2id$v=19$m=64,t=1,p=1$" + "A".repeat(n) + "$" + "A".repeat(n)"#,
            ),
        ],
        "if needsRehash(text, hashCost()) { 1 } else { 0 }",
    );
}

#[test]
fn a_uuid_of_any_length() {
    grows_with_its_text(
        "hostile-uuid",
        r#"import { Uuid } from "std/uuid""#,
        &[
            ("letters", r#""A".repeat(n)"#),
            ("hyphens", r#""-".repeat(n)"#),
        ],
        "match Uuid.parse(text) { Some(_) => 0, None => 1 }",
    );
}
