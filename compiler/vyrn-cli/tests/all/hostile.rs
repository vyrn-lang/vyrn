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
