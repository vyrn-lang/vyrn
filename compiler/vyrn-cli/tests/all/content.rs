//! Pages and data files read by `std/content`, through the `vyrn` binary: what a program gets,
//! and the line of the file at which an error stands.

use crate::common;
use std::path::Path;

const SHAPE: &str = r#"export type Line = String where value.byteLength > 0
export type Header = { export title: Line, export order: Int64, export tags: Array<String> }
"#;

const SHOW: &str = r##"import { content, Prose, Embed } from "std/content"
import { pages } from content("./c", "./shape", "Header")
import { print } from "std/io"

fn main() -> Int64 {
    for p in pages() {
        print("\{p.path} \{toJson(p.header)}")
        for s in p.sections {
            print("#\{s.anchor} \{s.heading}")
            for b in s.blocks {
                match b {
                    Prose(text) => print(toJson(text)),
                    Embed(label, target) => print("<\{label}> <\{target}>"),
                }
            }
        }
    }
    return 0
}
"##;

const HEADER: &str = "---\ntitle: \"t\"\norder: 1\ntags: []\n---\n";

/// What `main.vyrn` prints beside `files`, or the first line of its refusal.
fn said(tag: &str, program: &str, files: &[(&str, &[u8])]) -> String {
    let dir = common::scratch(tag);
    let put = |name: &str, text: &[u8]| {
        let file = Path::new(&*dir).join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    put("shape.vyrn", SHAPE.as_bytes());
    put("main.vyrn", program.as_bytes());
    for (name, text) in files {
        put(name, text);
    }
    let out = common::vyrn()
        .current_dir(&*dir)
        .args(["run", "main.vyrn"])
        .output()
        .expect("vyrn run");
    if out.status.success() {
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        let errs = String::from_utf8_lossy(&out.stderr).into_owned();
        errs.lines().next().unwrap_or("").to_string()
    }
}

/// What the page `a.md` reads as.
fn page(tag: &str, text: &str) -> String {
    said(tag, SHOW, &[("c/a.md", text.as_bytes())])
}

#[test]
fn pages_and_blocks_have_no_limit_of_512() {
    let count = SHOW.replace(
        "for p in pages() {",
        "print(\"\\{pages().length}\")\n    for p in pages().slice(0, 1) {",
    );
    let long = format!("{HEADER}{}", "p\n\n".repeat(600));
    let names: Vec<String> = (0..600).map(|n| format!("c/p{n}.md")).collect();
    let mut files: Vec<(&str, &[u8])> = vec![("c/a.md", long.as_bytes())];
    files.extend(names.iter().map(|n| (n.as_str(), HEADER.as_bytes())));
    let out = said("content-many", &count, &files);
    assert!(out.starts_with("601\n/a "), "{out}");
    assert_eq!(out.matches("\"p\"").count(), 600, "{out}");
}

#[test]
fn a_page_that_cannot_be_read_says_why() {
    assert_eq!(
        said("content-bytes", SHOW, &[("c/a.md", b"---\n\xff\n---\n")]),
        "c/a.md:1:1: cannot read this page: byte 4 of `./c/a.md` is not text in utf-8"
    );
    let out = said("content-none", SHOW, &[]);
    assert!(out.contains("cannot read the directory: "), "{out}");
}

#[test]
fn pages_are_sorted_by_path() {
    let page = HEADER.as_bytes();
    let files = [("c/a.md", page), ("c/a-b.md", page), ("c/a/x.md", page)];
    let out = said("content-order", SHOW, &files);
    let paths: Vec<&str> = (out.lines().filter_map(|l| l.split(' ').next())).collect();
    assert_eq!(paths, ["/a", "/a-b", "/a/x"]);
}

#[test]
fn a_header_s_value_takes_more_lines_and_a_comment_may_follow_it() {
    let text = "---\n// c\ntitle: \"\"\"one\ntwo: \"\"\" // note\norder: 1,\ntags: [\"a\", // b\n  \"c\",\n]\n---\n";
    let want = "/a {\"title\":\"one\\ntwo: \",\"order\":1,\"tags\":[\"a\",\"c\"]}\n";
    assert_eq!(page("content-lines", text), want);
    let windows = text.replace('\n', "\r\n");
    assert_eq!(page("content-crlf", &windows), want);
    assert_eq!(page("content-mark", &format!("\u{feff}{windows}")), want);
}

#[test]
fn a_fault_of_a_header_stands_at_its_line() {
    let at = |from: &str, to: &str| {
        let said = page("content-fault", &HEADER.replace(from, to));
        said.split(": ").next().unwrap_or("").to_string()
    };
    assert_eq!(at("order", "title"), "c/a.md:3:1");
    assert_eq!(at("order: 1", "order: 1 +"), "c/a.md:3:10");
    assert_eq!(at("order: 1", "order: \"1"), "c/a.md:3:8");
    assert_eq!(at("order: 1", "what is this"), "c/a.md:3:1");
}

#[test]
fn a_header_of_a_wrong_type_is_refused_where_it_starts() {
    let out = page("content-type", &HEADER.replace("\"t\"", "\"\""));
    assert!(
        out.starts_with("c/a.md:2:1: \"\" does not satisfy `Line`"),
        "{out}"
    );
}

#[test]
fn a_heading_has_a_name_that_an_address_can_hold() {
    let at = |heading: &str| page("content-name", &format!("{HEADER}\n## {heading}\n\nx\n"));
    for bad in ["!!!", "A {#a b}", "A {#a\"b}", "A {#}", "A {#a\tb}"] {
        let out = at(bad);
        assert!(
            out.starts_with("c/a.md:7:1: `#") && out.contains("names no place"),
            "{bad}: {out}"
        );
    }
    for (good, name) in [
        ("!!! {#wow}", "wow"),
        ("\u{e9}", "\u{e9}"),
        ("A {#a_b-2.1:c/d}", "a_b-2.1:c/d"),
    ] {
        let out = at(good);
        assert!(out.contains(&format!("\n#{name} ")), "{good}: {out}");
    }
}

#[test]
fn a_fault_of_a_data_file_stands_at_its_record() {
    let program = r#"import { von } from "std/content"
import { document } from von("./d.von")
import { print } from "std/io"
fn main() -> Int64 {
    print(toJson(document()))
    return 0
}
"#;
    let text = "import type { List, Row } from \"./list\"\n\nList {\n  rows: [\n    Row {\n      name: \"a\",\n    },\n    Row { name: \"\"\"b\nc\"\"\" }, // b\n  ],\n}\n";
    let list = "import { Line } from \"./shape\"\nexport type Row = { export name: Line }\nexport type List = { export rows: Array<Row> }\n";
    let at = |text: &str| {
        said(
            "content-von",
            program,
            &[("list.vyrn", list.as_bytes()), ("d.von", text.as_bytes())],
        )
    };
    assert_eq!(
        at(text),
        "{\"rows\":[{\"name\":\"a\"},{\"name\":\"b\\nc\"}]}\n"
    );
    for (from, to, place) in [
        ("\"a\"", "\"\"", "d.von:5:5: \"\" does not satisfy `Line`"),
        (
            "Row { name",
            "Row { nam",
            "d.von:8:5: record `Row` has no field `nam`",
        ),
    ] {
        let out = at(&text.replace(from, to));
        assert!(out.starts_with(place), "{out}");
    }
}
