//! Text in other encodings at the edges of a program: files (`std/files`), standard input
//! (`std/io/input`) and the names of `std/text/encodings`. `scripts/encodings-check.mjs`
//! compares the tables with the Encoding Standard.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::common;
use common::scratch;

/// Runs `vyrn` in `dir` with `input` as its standard input; gives whether it succeeded, its
/// stdout and its stderr.
fn vyrn(dir: &Path, args: &[&str], input: &[u8]) -> (bool, String, String) {
    let mut child = (Command::new(env!("CARGO_BIN_EXE_vyrn")).current_dir(dir))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("vyrn runs");
    // A program that stops before the end of its input closes the pipe.
    let _ = child.stdin.take().expect("a pipe").write_all(input);
    let out = child.wait_with_output().expect("vyrn ends");
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

fn utf16(text: &str, little: bool) -> Vec<u8> {
    let of = |u: u16| {
        if little {
            u.to_le_bytes()
        } else {
            u.to_be_bytes()
        }
    };
    text.encode_utf16().flat_map(of).collect()
}

const FILES: &str = r#"import { print } from "std/io"
import { appendFile, readFile, readFileBytes, writeFile } from "std/files"

fn show<T: Show, E: Show>(r: Result<T, E>) {
    match r {
        Ok(v) => { print("\{v}") }
        Err(why) => { print("\{why}") }
    }
}

fn main() -> Int64 {
    show(writeFile("a.txt", "Їжак\n", encoding: "windows-1251"))
    show(appendFile("a.txt", "і кіт", encoding: "windows-1251"))
    show(readFileBytes("a.txt"))
    show(readFile("a.txt", encoding: "windows-1251"))
    show(readFile("a.txt"))
    show(writeFile("a.txt", "5 ₴", encoding: "windows-1251"))
    show(readFile("a.txt", encoding: "windows-1251"))
    show(writeFile("b.txt", "\u{feff}a\u{1f600}", encoding: "utf-16le"))
    show(readFile("b.txt", encoding: "utf-16be"))
    show(readFile("none.txt", encoding: "koi8-u"))
    return 0
}
"#;

/// A file goes out and comes back in another encoding. What the encoding does not have is an
/// error with its place, and then the file stays as it was.
#[test]
fn a_file_is_read_and_written_in_its_encoding() {
    let dir = scratch("encodings-files");
    std::fs::write(dir.join("app.vyrn"), FILES).unwrap();
    let says = "true\ntrue\n[175, 230, 224, 234, 10, 179, 32, 234, 179, 242]\nЇжак\nі кіт\n\
                byte 0 of `a.txt` is not text in utf-8\n\
                cannot write `a.txt`: `₴` at byte 2 does not exist in windows-1251\nЇжак\nі кіт\n\
                true\na\u{1f600}\ncannot find `none.txt`\n";
    assert_eq!(
        vyrn(&dir, &["run", "app.vyrn"], b""),
        (true, says.into(), String::new())
    );
}

fn lines(encoding: &str) -> String {
    format!(
        r#"import {{ print }} from "std/io"
import {{ openInput }} from "std/io/input"

fn main() -> Int64 {{
    let mut input = openInput(encoding: "{encoding}")
    while true {{
        match input.readLine() {{
            Ok(None) => {{ return 0 }}
            Ok(Some(line)) => {{ print("[\{{line}}]") }}
            Err(why) => {{ print("\{{why}}") }}
        }}
    }}
    return 0
}}
"#
    )
}

/// `openInput` cuts lines at the line breaks of the encoding. The characters below have the
/// byte of `\n` as their first byte, their last one, or both.
#[test]
fn a_line_of_input_ends_where_its_encoding_says() {
    let dir = scratch("encodings-input");
    let text = "Їжак\r\n\n\u{a0a}\u{a00}\u{10a}\u{d0a}\n\u{1f60a}";
    let says = "[Їжак]\n[]\n[\u{a0a}\u{a00}\u{10a}\u{d0a}]\n[\u{1f60a}]\n";
    let marked = [b"\xfe\xff".to_vec(), utf16(text, false)].concat();
    let cases = [
        ("utf-8", text.as_bytes().to_vec(), says),
        ("utf-16le", utf16(text, true), says),
        ("utf-16be", utf16(text, false), says),
        ("utf-16le", marked, says),
        (
            "koi8-u",
            b"\xb7\xd6\xc1\xcb\r\n\nx".to_vec(),
            "[Їжак]\n[]\n[x]\n",
        ),
        (
            "utf-8",
            b"a\nb \xff\nc".to_vec(),
            "[a]\nline 2 of the input: byte 2 is not text in utf-8\n[c]\n",
        ),
        (
            "utf-16le",
            b"a\0\n".to_vec(),
            "line 1 of the input: byte 2 is not text in utf-16le\n",
        ),
        ("utf-16le", b"\xff\xfe".to_vec(), ""),
    ];
    for (encoding, input, says) in cases {
        std::fs::write(dir.join("app.vyrn"), lines(encoding)).unwrap();
        let got = vyrn(&dir, &["run", "app.vyrn"], &input);
        assert_eq!(
            got,
            (true, says.into(), String::new()),
            "{encoding} {input:?}"
        );
    }
}

/// A line that is not UTF-8 stops the program. It once read as the end of the input, so a
/// count of lines was wrong without a word.
#[test]
fn read_line_stops_at_a_line_that_is_not_utf8() {
    let dir = scratch("encodings-readline");
    let src = r#"import { print, readLine } from "std/io"

fn main() -> Int64 {
    while let Some(line) = readLine() {
        print(line)
    }
    return 0
}
"#;
    std::fs::write(dir.join("app.vyrn"), src).unwrap();
    let (ok, out, err) = vyrn(&dir, &["run", "app.vyrn"], b"a\nb\xff\nc\n");
    assert!(
        !ok && out == "a\n" && err.contains("`openInput` of `std/io/input`"),
        "{out}{err}"
    );
    assert_eq!(
        vyrn(&dir, &["run", "app.vyrn"], b"a\r\n\nb\r"),
        (true, "a\n\nb\n".into(), String::new())
    );
}
