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
fn code_of_openers() {
    grows_with_its_text(
        "hostile-code",
        r#"import { inksOf, languagesIn } from "std/highlight"
import { languages } from languagesIn("std/highlight")

/// The coloured parts of `text` in each of some languages, and one more.
fn parts(text: String) -> Int64 {
    let all = languages()
    let mut n = 1
    for lang in ["swift", "rust", "sh", "md", "tsx", "html"] {
        n = n + inksOf(all, lang, text).length
    }
    return n
}"#,
        &[
            ("raw strings", r##""#".repeat(n)"##),
            ("type arguments", r#""a<".repeat(n / 2)"#),
            ("heredocs", r#""<<a\n".repeat(n / 4)"#),
            ("fences", r#""````\n```\n".repeat(n / 9)"#),
            ("holes in strings", r#""\"$(".repeat(n / 3)"#),
            ("scripts", r#""<script>`${".repeat(n / 11)"#),
        ],
        "parts(text)",
    );
}

#[test]
fn a_patch_as_html() {
    grows_with_its_text(
        "hostile-patch",
        r#"import { diffMarkup } from "std/codekit"
import { markupString } from "std/html"
import { patchFiles } from "std/text/diff"

/// The size of the HTML of each file of the patch `text`.
fn written(text: String) -> Int64 {
    let mut n = 0
    for d in patchFiles(text) {
        n = n + markupString(diffMarkup(d, true, "Undo")).byteLength
    }
    return n
}"#,
        &[
            (
                "hunks",
                r#""--- a/x.rs\n+++ b/x.rs\n" + "@@ -1 +1 @@\n-a\n+b\n".repeat(n / 19)"#,
            ),
            (
                "one long line",
                r#""--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-" + "a b ".repeat(n / 8) + "\n+" + "a c ".repeat(n / 8) + "\n""#,
            ),
            (
                "headings",
                r#""--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@ " + "<".repeat(n) + "\n-a\n+b\n""#,
            ),
        ],
        "written(text)",
    );
}
