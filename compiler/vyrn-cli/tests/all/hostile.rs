//! Text from a stranger costs a reader of `std` time in proportion to its length.

use crate::common;
use std::process::Command;

/// Fails if eight times the text takes one of `shapes` more than 22 times as long: linear
/// work takes eight times as long and quadratic work 64, and a text that leaves the cache
/// costs up to twice as much for each byte. Each of `shapes` is a name and the expression of
/// its text of size `n`. `read` is what runs on `text`, and gives the size
/// of its answer. The best of five runs counts. A shape fails when three measurements in a
/// row say so: another program can slow all five runs of one size, which take 10 ms together.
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
        let mut small = best(shape, 25000)
        let mut big = best(shape, 200000)
        for _ in 0..2 {{
            if big > small * 22 {{
                small = best(shape, 25000)
                big = best(shape, 200000)
            }}
        }}
        if big > small * 22 {{
            print("\{{shape}}: \{{small}}, then \{{big}} for eight times the text")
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
            // Four times the depth, for as many lines.
            (
                "blank lines in deep lists",
                r#""- ".repeat(n / 3200) + "a" + "\n".repeat(20000)"#,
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

/// Two pieces of text that each lead FNV-1a's low 20 bits back to where they were, so
/// every row of them has one hash there.
const MADE_UP_KEYS: &str = r#"
fn madeUp(n: Int64) -> String {
    let mut keys: Array<String> = []
    for i in 0..n / 70 {
        let mut key = ""
        for b in 0..12 {
            key = key + (if (i >> b) & 1 == 1 { "527aa" } else { "lccfb" })
        }
        keys.push("\"\{key}\":1")
    }
    return "{" + String.join(keys, ",") + "}"
}
"#;

#[test]
fn json_as_a_tree() {
    grows_with_its_text(
        "hostile-json-tree",
        &format!("import {{ parseJson }} from \"std/json/reader\"\n{MADE_UP_KEYS}"),
        &[("made-up keys", "madeUp(n)")],
        "match parseJson(text) { Ok(_) => 1, Err(_) => 0 }",
    );
}

#[test]
fn json_as_a_type() {
    grows_with_its_text(
        "hostile-json-type",
        &format!("type Few = {{ id: Option<Int64> }}\n{MADE_UP_KEYS}"),
        &[("made-up keys", "madeUp(n)")],
        "match fromJson<Few>(text) { Valid(_) => 1, Invalid(_) => 0 }",
    );
}

#[test]
fn json_as_a_union_in_a_union() {
    grows_with_its_text(
        "hostile-json-union",
        r#"type Leaf = { tag: "leaf" }
type Branch = { next: Option<Tree>, pad: Option<String>, tag: "branch" }
type Tree = Leaf | Branch"#,
        &[(
            "the tag last",
            r#""{\"next\":".repeat(n / 2000) + "{\"pad\":\"" + "a".repeat(n) + "\",\"tag\":\"branch\"}" + ",\"tag\":\"branch\"}".repeat(n / 2000)"#,
        )],
        "match fromJson<Tree>(text) { Valid(_) => 1, Invalid(_) => 0 }",
    );
}

#[test]
fn json_under_a_long_key() {
    let shapes: &[(&str, &str)] = &[
        (
            "records",
            r#""{\"" + "k".repeat(n / 2) + "\":[" + "{},".repeat(n / 6) + "{}]}""#,
        ),
        (
            "wrong elements",
            r#""{\"" + "k".repeat(n / 2) + "\":[" + "1,".repeat(n / 4) + "1]}""#,
        ),
    ];
    grows_with_its_text(
        "hostile-json-key",
        "type One = { a: Option<Int64> }",
        shapes,
        "match fromJson<Map<String, Array<One>>>(text) { Valid(_) => 1, Invalid(i) => i.length }",
    );
}

/// Fails if the answer about a text of 200,000 bytes takes more than `most` bytes. A list
/// of faults is the usual cause: each holds a copy of text the sender chose. `read` runs
/// on `text` and gives the size of the answer.
fn answers_in_few_bytes(
    name: &str,
    declarations: &str,
    shapes: &[(&str, &str)],
    read: &str,
    most: u32,
) {
    let calls: String = shapes
        .iter()
        .map(|(shape, text)| format!("    tell(\"{shape}\", {text})\n"))
        .collect();
    let src = format!(
        r#"import {{ print }} from "std/io"
{declarations}

fn tell(shape: String, text: String) -> Unit {{
    let size = {read}
    if size == 0 || size > {most} {{
        print("\{{shape}}: \{{size}} bytes")
    }}
}}

fn main() -> Int64 {{
    let n = 200000
{calls}    return 0
}}
"#
    );
    let dir = common::scratch(name);
    let file = dir.join("answers.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file)
        .output()
        .expect("vyrn run");
    let errs = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{errs}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "",
        "these answers are too large, or empty"
    );
}

/// The size of the issues of a `Validation`, as a server sends them.
const ISSUES: &str = r#"
type Port = Int64 where port: 1 <= value <= 65535
fn sent<T>(v: consume Validation<T>) -> Int64 {
    return match v { Valid(_) => 0, Invalid(issues) => toJson(issues).byteLength }
}
"#;

#[test]
fn a_checked_value_of_many_faults() {
    answers_in_few_bytes(
        "hostile-validate",
        ISSUES,
        &[
            ("one long key", r#""k".repeat(n / 2)"#),
            ("a short key", r#""k""#),
        ],
        "sent(validate<Map<String, Array<Port>>>([text.copy(): Array.filled(5000, 0)]))",
        200_000,
    );
}

/// A value under a case of a union. The fields of `Deep` are records within records.
const CASES: &str = r#"
type Leaf = { n: Int64 }
type Kids = { items: Array<Node> }
type Node = Leaf | Kids
type Deep = { next: Option<Deep>, xs: Option<Array<Int64>>, must: Int64 }
type Held = Leaf | Deep
"#;

#[test]
fn json_of_cases_in_cases() {
    answers_in_few_bytes(
        "hostile-json-cases",
        &format!("{ISSUES}{CASES}"),
        &[(
            "a thousand faults in each",
            r#"("{\"Kids\":{\"items\":[" + "1,".repeat(999)).repeat(40) + "1" + "]}}".repeat(40)"#,
        )],
        "sent(fromJson<Node>(text))",
        200_000,
    );
}

#[test]
fn json_of_cases_with_two_members() {
    grows_with_its_text(
        "hostile-json-two-members",
        &format!(
            r#"{CASES}
/// A case of two members, which no union has, over a thousand faults at the depth `d`.
fn faulty(d: Int64) -> String {{
    return "{{\"Deep\":" + "{{\"next\":".repeat(d) + "{{\"xs\":[" + "\"\",".repeat(998) + "\"\"]}}"
        + "}}".repeat(d) + ",\"x\":1}}"
}}"#
        ),
        // Eight times the depth, for eight times the cases.
        &[(
            "dropped faults",
            r#""[" + (faulty(n / 2000) + ",").repeat(n / 6000) + "1]""#,
        )],
        "match fromJson<Array<Held>>(text) { Valid(_) => 0, Invalid(i) => i.length }",
    );
}

#[test]
fn json_of_long_keys_and_tags() {
    answers_in_few_bytes(
        "hostile-json-answer",
        &format!(
            r#"{ISSUES}
type A = {{ tag: "a", n: Int64 }}
type B = {{ tag: "b", n: Int64 }}
type Tagged = A | B

fn answer(shape: String, text: String) -> Int64 {{
    return match shape {{
        "numbers as keys" => sent(fromJson<Map<Int64, Int64>>(text)),
        "tags" => sent(fromJson<Array<Tagged>>(text)),
        _ => sent(fromJson<Map<String, Array<Port>>>(text)),
    }}
}}"#
        ),
        &[
            (
                "wrong elements",
                r#""{\"" + "k".repeat(900) + "\":[" + "0,".repeat(n / 2) + "0]}""#,
            ),
            (
                "one key twice",
                r#""{\"" + "k".repeat(n / 2) + "\":[],\"" + "k".repeat(n / 2) + "\":[]}""#,
            ),
            ("numbers as keys", r#""{\"" + "k".repeat(n) + "\":1}""#),
            (
                "tags",
                r#""[" + ("{\"tag\":\"" + "k".repeat(n / 1000) + "\"},").repeat(1000) + "1]""#,
            ),
        ],
        "answer(shape, text)",
        200_000,
    );
}

#[test]
fn json5_as_a_tree() {
    grows_with_its_text(
        "hostile-json5",
        &format!("import {{ parseJson5 }} from \"std/json/json5\"\n{MADE_UP_KEYS}"),
        &[
            ("made-up keys", "madeUp(n)"),
            ("digits", r#""9".repeat(n) + "." + "9".repeat(n)"#),
            ("comments", r#""/**/".repeat(n / 4) + "1""#),
            ("open comments", r#""[1 /*" + "*".repeat(n)"#),
            ("escapes", r#""'" + "\\u0061".repeat(n / 6) + "'""#),
        ],
        "match parseJson5(text) { Ok(_) => 1, Err(_) => 1 }",
    );
}

#[test]
fn a_long_json_number() {
    grows_with_its_text(
        "hostile-json-number",
        "",
        &[
            ("digits", r#""9".repeat(n)"#),
            ("places", r#""0." + "0".repeat(n) + "1""#),
            ("exponent", r#""1e" + "9".repeat(n)"#),
        ],
        "match fromJson<Float64>(text) { Valid(_) => 1, Invalid(_) => 1 }",
    );
}

#[test]
fn json_of_long_keys_as_von() {
    grows_with_its_text(
        "hostile-von",
        r#"import { jsonToVon } from "std/von"
import { parseJson } from "std/json/reader"
fn size(text: String) -> Int64 {
    let Ok(json) = parseJson(text) else { return 0 }
    return match jsonToVon(json, "T", "./t") { Ok(von) => von.byteLength, Err(_) => 0 }
}"#,
        &[
            (
                "items under a long key",
                r#""{\"a\": {\"" + "k".repeat(n / 2) + "\": [" + "1,".repeat(n / 4) + "1]}}""#,
            ),
            (
                "deep",
                r#""{\"a\": " + "[".repeat(100) + "1,".repeat(n / 2) + "1" + "]".repeat(100) + "}""#,
            ),
        ],
        "size(text)",
    );
}

#[test]
fn a_file_of_settings() {
    grows_with_its_text(
        "hostile-dotenv",
        r#"import { parseEnvFile } from "std/dotenv"
fn size(text: String) -> Int64 {
    return match parseEnvFile(text) { Ok(m) => m.length + 1, Err(why) => why.byteLength }
}"#,
        &[
            ("blanks", r#"" ".repeat(n)"#),
            ("open quotes", r#""A=\"\n".repeat(n / 4) + "B=\"""#),
            ("signs after a name", r##""A=" + "# ".repeat(n / 2)"##),
            ("escapes", r#""A=\"" + "\\n".repeat(n / 2) + "\"""#),
            ("one name again", r#""A=1\n".repeat(n / 4)"#),
            ("a name without an end", r#""a".repeat(n)"#),
            ("returns", r#""A=1\r".repeat(n / 4)"#),
        ],
        "size(text)",
    );
}

#[test]
fn a_page_of_text_and_marks() {
    grows_with_its_text(
        "hostile-html",
        r#"import { A, El, Text, toHtmlString } from "std/html"
import { htmlJson } from "std/html/json""#,
        &[
            ("marks", r#""<&\"".repeat(n / 3)"#),
            ("line breaks", r#""\r\n".repeat(n / 2)"#),
        ],
        r#"toHtmlString(El("pre", [A("title", text.copy())], [Text(text.copy())])).byteLength
            + htmlJson(Text(text.copy())).byteLength"#,
    );
}

#[test]
fn a_sent_form_of_many_controls() {
    grows_with_its_text(
        "hostile-form",
        r#"import { fieldOf, onSubmit, runHandler } from "std/html/events"

fn read(report: String) -> Int64 {
    runHandler(onSubmit(e -> {
        if let Some(_) = fieldOf(e, "none") {
            print("a control nobody sent")
        }
    }), report.split("&"))
    return report.byteLength
}"#,
        &[
            (
                "controls",
                r#""field=name%3Da%26value%3Db&".repeat(n / 26)"#,
            ),
            (
                "parts of a control",
                r#""field=" + "%26a%3D".repeat(n / 7)"#,
            ),
        ],
        "read(text)",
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

#[test]
fn a_search_for_a_made_up_word() {
    grows_with_its_text(
        "hostile-search",
        r#"/// What each search of `text` for a word of half its length says, and one more.
fn found(text: String) -> Int64 {
    let half = "a".repeat(text.byteLength / 2)
    let mut n = text.split("b" + half).length + text.replace(half + "b", "").byteLength
    for word in ["b" + half, half + "b", half + "b" + half] {
        n += if text.contains(word) { 1 } else { 0 }
        n += (text.indexOf(word) ?? 0) + (text.lastIndexOf(word) ?? 0)
    }
    return n
}"#,
        &[
            ("one letter", r#""a".repeat(n)"#),
            ("two letters", r#""ab".repeat(n / 2)"#),
        ],
        "found(text)",
    );
}

#[test]
fn a_diff_of_made_up_texts() {
    grows_with_its_text(
        "hostile-diff",
        r#"import { fileDiff, wordMarks } from "std/text/diff"

/// Each swap of two lines hides the next one, so a search for lines that occur once finds
/// one of them at a time.
fn nested(n: Int64) -> String {
    let mut before = ""
    let mut after = ""
    for k in 0..n / 30 {
        before += "L\{k + 1} L\{k} "
        after += "L\{k + 1} J L\{k} J "
    }
    return before + "|" + after
}

/// Words of four kinds, in an order that does not repeat.
fn kinds(n: Int64) -> String {
    let mut out = ""
    let mut x = 1
    for _ in 0..n / 2 {
        x = x * 1103515245 + 12345 & 2147483647
        out += ["a ", "b ", "c ", "| "][(x >> 16) % 4]
    }
    return out
}

/// The sizes of the diff by line and by word of the two halves of `text`.
fn compared(text: String) -> Int64 {
    let at = text.indexOf("|") ?? 0
    let parts = [text.substring(0, at), text.substring(at + 1)]
    let marks = wordMarks(parts[0], parts[1])
    return fileDiff("t", parts[0].replace(" ", "\n"), parts[1].replace(" ", "\n")).rows.length
        + marks.old.length + marks.new.length
}"#,
        &[
            ("swaps in swaps", "nested(n)"),
            (
                "no line alone",
                r#"kinds(n).replace("|", "b") + "|" + kinds(n).replace("|", "c")"#,
            ),
            (
                "nothing shared",
                r#""a ".repeat(n / 4) + "|" + "b ".repeat(n / 4)"#,
            ),
        ],
        "compared(text)",
    );
}

#[test]
fn a_loop_of_find_with_an_assertion() {
    grows_with_its_text(
        "hostile-regex-loop",
        r#"import { Regex } from "std/regex"

fn walked(pattern: String, text: String) -> Int64 {
    let mut found = 0
    if let Ok(re) = Regex.compile(pattern) {
        let mut from = 0
        while let Some(m) = re.find(text, from) {
            found += 1
            from = m.end
        }
    }
    return found
}
"#,
        &[("settings", r#""key=value ".repeat(n / 10)"#)],
        r#"walked("\\b[a-z]+=", text) + walked("(?<=key)=", text) + walked("[a-z]+(?==)", text)"#,
    );
}

#[test]
fn the_groups_of_a_pattern() {
    grows_with_its_text(
        "hostile-regex-groups",
        r#"import { Regex } from "std/regex"

fn grouped(pattern: String) -> Int64 {
    if let Ok(re) = Regex.compile(pattern) {
        if let Some(found) = re.captures("a".repeat(50)) {
            return match found.group(1) { Some(m) => m.end, None => 0 }
        }
    }
    return 0
}
"#,
        &[(
            "optional groups",
            r#""(?:" + "(a)?".repeat(n / 400) + "b?)*""#,
        )],
        "grouped(text)",
    );
}

#[test]
fn a_pattern_to_compile() {
    grows_with_its_text(
        "hostile-regex-pattern",
        r#"import { Regex } from "std/regex"

/// `n` characters from U+10000 on, every second one.
fn apart(n: Int64) -> String {
    let mut out: Array<UInt8> = []
    for i in 0..n {
        let c = 65536 + 2 * i
        out.push(UInt8(240 | (c >> 18)))
        out.push(UInt8(128 | ((c >> 12) & 63)))
        out.push(UInt8(128 | ((c >> 6) & 63)))
        out.push(UInt8(128 | (c & 63)))
    }
    return String.fromBytesOr(out, "")
}
"#,
        &[
            ("empty branches", r#""a" + "|".repeat(n / 4)"#),
            ("a class of many ranges", r#""[" + apart(n / 16) + "]""#),
            ("groups", r#""(a)".repeat(n / 12)"#),
        ],
        "(match Regex.compile(text) { Ok(re) => 1 + re.count(\"a\"), Err(w) => 0 })",
    );
}

#[test]
fn a_list_of_numbers_read_by_traverse() {
    grows_with_its_text(
        "hostile-traverse",
        r#"
fn length(s: String) -> Option<Int64> {
    return Some(s.byteLength)
}"#,
        &[("numbers", r#""1,".repeat(n / 2)"#)],
        "(text.split(\",\").traverse(length) ?? []).length",
    );
}
