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
    let wait = if read.contains("await ") {
        "await "
    } else {
        ""
    };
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
        let mut small = {wait}best(shape, 25000)
        let mut big = {wait}best(shape, 200000)
        for _ in 0..2 {{
            if big > small * 22 {{
                small = {wait}best(shape, 25000)
                big = {wait}best(shape, 200000)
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

/// A store on this machine gives the text as the answer to `list`.
#[test]
fn a_listing_of_a_bucket() {
    grows_with_its_text(
        "hostile-s3",
        r#"import { S3, S3Keys } from "std/s3"
import { Listener, Socket } from "std/sockets"
import { join } from "std/task"

fn store(l: Listener, xml: String) -> Int64 {
    let Ok(c) = await l.accept() else { return 0 }
    let _ = await c.read(65536)
    let _ = await c.write(bytes("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: \{xml.byteLength}\r\n\r\n\{xml}"))
    return 1
}

fn listed(text: String) -> Int64 {
    let Ok(l) = await Listener.open("127.0.0.1", 0) else { return 0 }
    let port = l.port
    let given = fork store(l, "<ListBucketResult>\{text}</ListBucketResult>")
    let keys = S3Keys { id: "k", secret: "s" }
    let _ = await S3.at("b", keys, "us-east-1", "http://127.0.0.1:\{port}").list()
    return await join(given)
}"#,
        &[
            (
                "keys without an end",
                r#""<Contents><Size>1</Size><Key>".repeat(n / 30)"#,
            ),
            (
                "one encoded key",
                r#""<EncodingType>url</EncodingType><Contents><Size>1</Size><Key>" + "%41+".repeat(n / 4) + "</Key></Contents>""#,
            ),
            (
                "files",
                r#""<Contents><Key>a</Key><Size>1</Size></Contents>".repeat(n / 48)"#,
            ),
            (
                "one key of references",
                r#""<Contents><Key>" + "&amp;".repeat(n / 5) + "</Key><Size>1</Size></Contents>""#,
            ),
        ],
        "await listed(text)",
    );
}

#[test]
fn a_log_line_of_escapes() {
    grows_with_its_text(
        "hostile-log",
        r#"import { logger, setLogging, Info, LogSink, LogLine } from "std/log"

let mut size = 0

type Size = {}

impl LogSink for Size {
    fn write(self, line: LogLine) {
        size = line.text().byteLength
    }
}

fn logged(text: String) -> Int64 {
    setLogging(Info, Size)
    logger("a").with(text.copy(), text).info(text)
    return size
}"#,
        &[
            ("line breaks", r#""\n".repeat(n)"#),
            ("turned text", r#""\u{202e}".repeat(n / 3)"#),
            ("quotes", r#""\"".repeat(n)"#),
        ],
        "logged(text)",
    );
}

#[test]
fn a_command_line_of_many_and_long_arguments() {
    grows_with_its_text(
        "hostile-command-line",
        r#"import { cli } from "std/cli"

@cli
type Few = { port: Option<Int64>, loud: Bool, files: Array<Int64> }

fn sizeOf(argv: Array<String>) -> Int64 {
    return match parseFew(argv) {
        Valid(few) => few.files.length + 1,
        Invalid(issues) => issues.length,
    }
}"#,
        &[
            ("flags", r#""-l ".repeat(n / 3)"#),
            ("values", r#""--port=1 ".repeat(n / 9)"#),
            ("unknown options", r#""-x ".repeat(n / 3)"#),
            ("refused arguments", r#""x ".repeat(n / 2)"#),
            ("one unknown name", r#""--" + "\u{1b}".repeat(n)"#),
            ("one number", r#""--port=" + "9".repeat(n)"#),
        ],
        r#"sizeOf(text.split(" "))"#,
    );
}

#[test]
fn metrics_of_a_long_label() {
    grows_with_its_text(
        "hostile-metrics",
        r#"import { Counter, metricsText } from "std/metrics"

let hits = Counter.of("hits_total", "Hits")

fn page(text: String) -> Int64 {
    hits.add(1.0, ["path": text.copy()])
    return metricsText().byteLength
}"#,
        &[("escapes", r#""\"\\\n".repeat(n / 3)"#)],
        "page(text)",
    );
}

/// A path that is too long for every system, and Windows takes 32,767 characters. None of its directories is made.
#[test]
fn a_directory_of_a_long_path() {
    grows_with_its_text(
        "hostile-path",
        r#"import { createDir } from "std/files""#,
        &[("directories", r#""a/".repeat(n)"#)],
        "match createDir(text) { Ok(_) => 1, Err(_) => 2 }",
    );
}

/// What a database server answers is read in time proportional to its length. The program is its
/// own server.
#[test]
fn answers_of_a_database_server() {
    let src = r#"import { print } from "std/io"
import { cancel } from "std/task"
import { monotonic } from "std/time"
import { Duration } from "std/time/duration"
import { Listener, Socket } from "std/sockets"
import { Redis } from "std/database/redis"
import { MySql } from "std/database/mysql"
import { Postgres } from "std/database/postgres"
import { Database, sql } from "std/database/sql"

/// Greets each client with `first`, and answers what it sends with each of `says` in turn.
fn serving(
    l: consume Listener,
    first: consume Array<UInt8>,
    says: consume Array<Array<UInt8>>,
) -> Int64 {
    while true {
        let Ok(c) = await l.accept() else {
            return 0
        }
        let _ = await c.write(first)
        for b in says {
            let _ = await c.read(4096)
            let _ = await c.write(b)
        }
        let _ = await c.read(4096)
    }
    return 0
}

fn message(kind: UInt8, body: consume Array<UInt8>) -> Array<UInt8> {
    let n = body.length + 4
    let mut out = [kind]
    for k in [24, 16, 8, 0] {
        out.push(UInt8(n >> k & 255))
    }
    out.append(body)
    return out
}

/// A packet of MySQL. The client does not read its number.
fn packet(body: consume Array<UInt8>) -> Array<UInt8> {
    let n = body.length
    let mut out = [UInt8(n & 255), UInt8(n >> 8 & 255), UInt8(n >> 16 & 255), 1]
    out.append(body)
    return out
}

/// What a server of `kind` says up to the first query: its greeting, then an answer to each
/// message of the client.
fn login(kind: String) -> Array<Array<UInt8>> {
    match kind {
        "redis" => {
            return [[], bytes("+PONG\r\n")]
        }
        "postgres" => {
            return [
                [],
                bytes("R\u{0}\u{0}\u{0}\u{8}\u{0}\u{0}\u{0}\u{0}Z\u{0}\u{0}\u{0}\u{5}I"),
            ]
        }
        _ => {
            let mut hello = bytes("\u{a}8\u{0}")
            hello.append([1, 0, 0, 0])
            hello.append(bytes("abcdefgh\u{0}"))
            hello.append([255, 247, 45, 2, 0, 255, 255, 21])
            hello.append(repeated([0], 10))
            hello.append(bytes("abcdefghijkl\u{0}mysql_native_password\u{0}"))
            let ok: Array<UInt8> = [0, 0, 0, 2, 0, 0, 0]
            let prepared = packet([0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            return [packet(hello), packet(ok.copy()), packet(ok), prepared]
        }
    }
}

fn repeated(b: Array<UInt8>, times: Int64) -> Array<UInt8> {
    let mut out: Array<UInt8> = []
    for _ in 0..times {
        out.append(b.copy())
    }
    return out
}

/// What a server says of `n` bytes, in the worst way `shape`.
fn hostile(shape: String, n: Int64) -> Array<UInt8> {
    let mut out: Array<UInt8> = []
    match shape {
        "redis list" => {
            out = bytes("*\{n / 4}\r\n")
            out.append(repeated(bytes(":1\r\n"), n / 4))
        }
        "redis lists in lists" => {
            out = bytes("*\{n / 128}\r\n")
            out.append(repeated(bytes("*1\r\n".repeat(31) + ":1\r\n"), n / 128))
        }
        "redis reason" => {
            out = bytes("-")
            out.append(repeated([255], n))
            out.append(bytes("\r\n"))
        }
        "redis line" => {
            out = bytes("+" + "a\n".repeat(n / 2) + "\r\n")
        }
        "postgres rows" => {
            out = message(
                'T',
                [0, 1, 'n', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 23, 0, 4, 0, 0, 0, 0, 0, 0],
            )
            out.append(repeated(message('D', [0, 1, 0, 0, 0, 0]), n / 11))
            out.append(message('Z', ['I']))
        }
        "postgres notices" => {
            out = repeated(message('N', []), n / 5)
            out.append(message('Z', ['I']))
        }
        "postgres reason" => {
            let mut b = bytes("M")
            b.append(repeated([195], n))
            b.append([0, 0])
            out = message('E', b)
            out.append(message('Z', ['I']))
        }
        "postgres fields" => {
            let mut b = repeated(['C', 0], n / 2)
            b.push(0)
            out = message('E', b)
            out.append(message('Z', ['I']))
        }
        "mysql rows" => {
            let mut column: Array<UInt8> = [0, 0, 0, 0, 1, 'n', 0, 12]
            column.append([45, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0])
            out = packet([1])
            out.append(packet(column))
            out.append(repeated(packet([0, 0, 7]), n / 7))
            out.append(packet([254, 0, 0, 2, 0, 0, 0]))
        }
        "mysql columns" => {
            let count = n / 5
            out = packet([
                253,
                UInt8(count & 255),
                UInt8(count >> 8 & 255),
                UInt8(count >> 16 & 255),
            ])
            out.append(repeated(packet([0]), count))
            out.append(packet([0]))
            out.append(packet([254, 0, 0, 2, 0, 0, 0]))
        }
        _ => {},
    }
    return out
}

fn best(shape: String, n: Int64) -> Duration {
    let mut least = Duration.hours(1)
    for _ in 0..3 {
        let Ok(l) = await Listener.open("127.0.0.1", 0) else {
            print("no port")
            return least
        }
        let kind = shape.split(" ")[0].copy()
        let first = login(kind)[0].copy()
        let mut says = login(kind).slice(1)
        says.push(hostile(shape, n))
        let site = "127.0.0.1:\{l.port}"
        let server = fork serving(l, first, says)
        let from = monotonic()
        match kind {
            "redis" => {
                let _ = await Redis.at("redis://" + site, 1).command(["GET", "k"])
            }
            "postgres" => {
                let _ = await Postgres.at("\{kind}://ada@\{site}/app", 1).query(sql"SELECT 1")
            }
            _ => {
                let _ = await MySql.at("\{kind}://ada@\{site}/app", 1).query(sql"SELECT 1")
            }
        }
        let took = monotonic() - from
        cancel(server)
        least = if took < least { took } else { least }
    }
    return least
}

fn main() -> Int64 {
    for shape in [
        "redis list", "redis lists in lists", "redis reason", "redis line", "postgres rows",
        "postgres notices", "postgres reason", "postgres fields", "mysql rows", "mysql columns",
    ] {
        let small = await best(shape, 100000)
        let big = await best(shape, 400000)
        if big > small * 8 {
            print("\{shape}: \{small}, then \{big} for four times the bytes")
        }
    }
    return 0
}
"#;
    let dir = common::scratch("hostile-databases");
    let file = dir.join("grows.vyrn");
    std::fs::write(&file, src).unwrap();
    let out = (Command::new(env!("CARGO_BIN_EXE_vyrn"))
        .arg("run")
        .arg(&file))
    .output()
    .expect("vyrn run");
    let said = String::from_utf8_lossy(&out.stdout);
    let errs = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{errs}");
    assert_eq!(said, "", "these grow faster than their answer");
}

#[test]
fn a_query_with_a_name_and_a_list_of_any_text() {
    grows_with_its_text(
        "hostile-sql",
        r#"import { listed, sql, sqlName } from "std/database/sql""#,
        &[
            ("quotes", r#""\"".repeat(n)"#),
            ("items", r#""a,".repeat(n / 2)"#),
        ],
        r#"sql"SELECT \{sqlName(text)} IN (\{listed(text.split(","))})".values.length"#,
    );
}

#[test]
fn text_in_another_encoding() {
    grows_with_its_text(
        "hostile-encodings",
        r#"import { decodeText, encodeText } from "std/text/encodings"

fn size(text: String) -> Int64 {
    let Ok(b) = encodeText(text, "windows-1256") else { return 0 }
    let Ok(back) = decodeText(b, "utf-16le") else { return b.length }
    return back.byteLength
}"#,
        &[
            ("letters", r#""\u{67e}\u{6d2}".repeat(n / 4)"#),
            ("surrogates", r#""\u{a0}".repeat(n / 2) + "a""#),
        ],
        "size(text)",
    );
}
