//! Standard input and output that are closed, full, broken or not text, on both hosts: nothing
//! is lost in silence, and no failure is blamed on another file.

use crate::common::*;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// `src` under `vyrn run` and as a native program, in `dir`.
fn both(dir: &Path, src: &str) -> [Command; 2] {
    std::fs::write(dir.join("p.vyrn"), src).expect("write the program");
    let exe = dir.join("p.exe");
    let built = vyrn()
        .args(["build", "p.vyrn", "-o"])
        .arg(&exe)
        .current_dir(dir)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let mut engine = vyrn();
    engine.args(["run", "p.vyrn"]).current_dir(dir);
    let mut native = Command::new(exe);
    native.current_dir(dir);
    [engine, native]
}

/// The end of `cmd` after it read `input`.
fn fed(cmd: &mut Command, input: &[u8]) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start it");
    let mut to = child.stdin.take().expect("its input");
    // A program that stops early leaves the rest unread.
    let _ = to.write_all(input);
    drop(to);
    child.wait_with_output().expect("its end")
}

const LINES: &str = r#"import { print, readLine } from "std/io"

fn main() -> Int64 {
    let mut n = 0
    while let Some(line) = readLine() {
        n += 1
        print("\{n} \{line.byteLength}")
    }
    print("end")
    return 0
}
"#;

#[test]
fn only_the_end_of_the_input_ends_it() {
    let dir = scratch("streams-in");
    for mut c in both(&dir, LINES) {
        let good = fed(&mut c, "a\r\n\n\u{e9}\nb\r".as_bytes());
        assert_eq!(norm(&good.stdout), "1 1\n2 0\n3 2\n4 2\nend\n");
        let bad = fed(&mut c, b"one\n\xff\xfe\nthree\n");
        assert_eq!(bad.status.code(), Some(1));
        assert_eq!(norm(&bad.stdout), "1 3\n");
        let says = norm(&bad.stderr);
        assert!(
            says.contains("a line of standard input is not valid UTF-8"),
            "{says}"
        );
    }
}

#[cfg(unix)]
#[test]
fn an_input_that_cannot_be_read_is_no_end() {
    let dir = scratch("streams-folder");
    for mut c in both(&dir, LINES) {
        let folder = std::fs::File::open(&*dir).expect("open the folder");
        let out = c.stdin(folder).output().expect("run it");
        let says = norm(&out.stderr);
        assert!(says.contains("standard input could not be read"), "{says}");
        assert_eq!(out.status.code(), Some(1));
    }
}

/// The one who answers sees the question first: a pipe here, which a person's terminal is like.
#[test]
fn a_question_is_shown_before_its_answer_is_read() {
    let _end = deadline("a_question_is_shown_before_its_answer_is_read", 60);
    let dir = scratch("streams-asks");
    let src = r#"import { print, readLine, writeStdout } from "std/io"

fn main() -> Int64 {
    writeStdout("name? ".bytes())
    print("hello \{readLine() ?? "nobody"}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start it");
        let mut from = child.stdout.take().expect("its output");
        let mut asked = [0; 6];
        from.read_exact(&mut asked).expect("the question");
        assert_eq!(&asked, b"name? ");
        let mut to = child.stdin.take().expect("its input");
        to.write_all(b"max\n").expect("answer");
        let mut rest = String::new();
        from.read_to_string(&mut rest).expect("the rest");
        assert_eq!(norm(rest.as_bytes()), "hello max\n");
        child.wait().expect("its end");
    }
}

/// `/dev/full` refuses each write, as a full disk does.
#[cfg(target_os = "linux")]
#[test]
fn a_lost_result_is_a_failure_of_the_program_and_of_no_file() {
    let dir = scratch("streams-full");
    let src = r#"import { print } from "std/io"
import { writeFile } from "std/files"

fn main() -> Int64 {
    match writeFile("first.txt", "1") {
        Ok(_) => {}
        Err(_) => { return 3 }
    }
    print("a result")
    match writeFile("kept.txt", "2") {
        Ok(_) => { return 0 }
        Err(_) => { return 4 }
    }
}
"#;
    for mut c in both(&dir, src) {
        let full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .expect("open /dev/full");
        let out = c.stdout(full).output().expect("run it");
        let says = norm(&out.stderr);
        assert!(
            says.contains("standard output could not be written"),
            "{says}"
        );
        assert_eq!(out.status.code(), Some(1));
    }
}

/// `vyrn run p.vyrn | head -1` ends when `head` does.
#[cfg(unix)]
#[test]
fn a_program_ends_when_its_reader_has_left() {
    let _end = deadline("a_program_ends_when_its_reader_has_left", 60);
    let dir = scratch("streams-left");
    let src = r#"import { print } from "std/io"

fn main() -> Int64 {
    while true { print("again") }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let mut child = c
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start it");
        let mut first = [0; 6];
        let mut from = child.stdout.take().expect("its output");
        from.read_exact(&mut first).expect("a line");
        drop(from);
        let out = child.wait_with_output().expect("its end");
        assert_eq!(norm(&out.stderr), "");
        assert!(!out.status.success());
    }
}

/// An argument may hold any bytes, and a String may not.
#[cfg(target_os = "linux")]
#[test]
fn an_argument_that_is_not_utf8_is_a_valid_string() {
    use std::os::unix::ffi::OsStrExt;
    let dir = scratch("streams-args");
    let src = r#"import { print } from "std/io"
import { args } from "std/env"

fn main() -> Int64 {
    print(toJson(args()))
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let odd = std::ffi::OsStr::from_bytes(b"caf\xe9 \xf0\x9f\x8d\x95");
        let out = c.arg("\u{e9}").arg(odd).output().expect("run it");
        assert_eq!(
            norm(&out.stdout),
            "[\"\u{e9}\",\"caf\u{fffd} \u{1f355}\"]\n",
            "{}",
            norm(&out.stderr)
        );
    }
}
