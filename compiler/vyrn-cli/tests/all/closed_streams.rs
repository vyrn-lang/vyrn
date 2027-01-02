//! Standard input, output and error that are closed from the start, on both hosts. The next file
//! that such a program opens may get the number of a closed stream, and then takes what was
//! printed, or a command's pipe does.

use crate::common::*;
use crate::process::hosts;
use std::process::Command;

const SRC: &str = r#"import { print, printError, readLine } from "std/io"
import { readFile, writeFile } from "std/files"
import { Command, runCommand } from "std/process"

fn main() -> Int64 {
    let wrote = match writeFile("kept.txt", "whole") {
        Ok(_) => "ok",
        Err(e) => "\{e}",
    }
    print("a result")
    printError("a word")
    let line = readLine() ?? "no line"
    let ran = await runCommand(Command.of("sh", ["-c", "cat; echo one; echo two >&2"]))
    let said = match ran {
        Ok(o) => "\{o.text()} \{o.errorText()} \{o.code}",
        Err(e) => "\{e}",
    }
    let kept = readFile("kept.txt") ?? "nothing"
    let _ = writeFile("said.txt", "\{wrote}, \{line}, \{said}, \{kept}")
    return 0
}
"#;

#[test]
fn a_closed_stream_lends_its_number_to_no_file() {
    let _end = deadline("a_closed_stream_lends_its_number_to_no_file", 120);
    let dir = scratch("streams-closed");
    std::fs::write(dir.join("p.vyrn"), SRC).expect("write the program");
    for c in hosts(&dir, "p.vyrn", &dir.join("p.exe")) {
        for closed in ["<&-", ">&-", "2>&-", "<&- >&-", "<&- >&- 2>&-"] {
            let _ = std::fs::remove_file(dir.join("said.txt"));
            let mut shell = Command::new("sh");
            shell
                .args(["-c", &format!("exec \"$@\" {closed}"), "sh"])
                .arg(c.get_program())
                .args(c.get_args())
                .envs(c.get_envs().filter_map(|(k, v)| Some((k, v?))))
                .current_dir(&*dir)
                .stdin(std::process::Stdio::null());
            let out = shell.output().expect("run it");
            assert!(out.status.success(), "{closed}: {}", norm(&out.stderr));
            let said = std::fs::read_to_string(dir.join("said.txt")).expect("what it saw");
            assert_eq!(said, "ok, no line, one two 0, whole", "{closed}");
            let words = (norm(&out.stdout), norm(&out.stderr));
            let open = |mark: &str, line: &str| match closed.contains(mark) {
                true => String::new(),
                false => format!("{line}\n"),
            };
            // `2>&-` holds `>&-`, and closes standard error alone.
            let first = closed.replace("2>&-", "");
            let result = if first.contains(">&-") {
                ""
            } else {
                "a result\n"
            };
            assert_eq!(
                words,
                (result.to_string(), open("2>&-", "a word")),
                "{closed}"
            );
        }
    }
}
