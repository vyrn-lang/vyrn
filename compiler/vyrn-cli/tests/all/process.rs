//! `std/process` on both hosts, which link one C source: programs started, fed, read, killed
//! and refused, `exit` from a request, and the requests to stop.

use crate::common;
use common::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/processes")
}

/// `<from>/<name>` under `vyrn run`, and its native build at the path given.
pub fn hosts(from: &Path, name: &str, exe: &Path) -> [Command; 2] {
    let built = vyrn()
        .args(["build", name, "-o"])
        .arg(exe)
        .current_dir(from)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{name}: {}", norm(&built.stderr));
    let mut engine = vyrn();
    engine.args(["run", name]).current_dir(from);
    [engine, Command::new(exe)]
}

/// The program starts its own native build: every argument, variable and byte arrives as it
/// was given, both streams come back or are shared, and a cancelled wait ends a child that
/// would sleep for ten minutes.
#[test]
fn a_program_starts_others_on_both_hosts() {
    let _end = deadline("a_program_starts_others_on_both_hosts", 120);
    let dir_ = scratch("processes");
    let exe = dir_.join("child.exe");
    for mut c in hosts(&dir(), "run.vyrn", &exe) {
        let out = c.arg(&exe).stdin(Stdio::null()).output().expect("run it");
        assert_eq!(
            norm(&out.stdout),
            "7 [child]
[a b]
[]
[q\"q]
[back\\]
[sp ace\\]
[*]
[\u{e9}]
SET=x=y z
read one
read two / to standard error
true
before a shared one
[child]
[shared]
SET=unset
7  / 
the folder is not there
no such program
killed
"
        );
        assert_eq!(norm(&out.stderr), "to standard error\n");
        assert_eq!(out.status.code(), Some(0));
    }
}

/// A cancelled command lets go of its pipes though a program it started holds the other ends:
/// that one's next write fails, so it never writes the file. A name of no variable starts
/// nothing.
#[cfg(unix)]
#[test]
fn a_cancelled_command_lets_go_of_what_its_children_hold() {
    let _end = deadline("a_cancelled_command_lets_go", 120);
    let dir = scratch("letsgo");
    let src = r#"import { print } from "std/io"
import { Command, runCommand } from "std/process"
import { Duration } from "std/time/duration"
import { sleep, timeout } from "std/task"

fn main() -> Int64 {
    let script = "(sleep 1; echo x && echo held > held) & sleep 8"
    match await timeout(Duration.millis(300), fork runCommand(Command.of("sh", ["-c", script]))) {
        Some(_) => print("ended"),
        None => print("gave up"),
    }
    await sleep(Duration.millis(1500))
    for name in ["A=B", ""] {
        let mut c = Command.of("sh", ["-c", "echo started"])
        c.variables[name.copy()] = "x"
        match await runCommand(c) {
            Ok(done) => print(done.text()),
            Err(e) => print(e.reason()),
        }
    }
    return 0
}
"#;
    std::fs::write(dir.join("gives.vyrn"), src).expect("write the program");
    for mut c in hosts(&dir, "gives.vyrn", &dir.join("gives.exe")) {
        let out = c.current_dir(&dir).output().expect("run the program");
        assert_eq!(
            norm(&out.stdout),
            "gave up\n`A=B` is no name of a variable\n`` is no name of a variable\n",
            "{}",
            norm(&out.stderr)
        );
        assert!(!dir.join("held").exists(), "a pipe was still open");
    }
}

/// `exit` in a request ends the server with its code, though a trap there ends the request
/// alone; what was printed before it is written.
#[test]
fn an_exit_in_a_request_ends_the_server() {
    let _end = deadline("an_exit_in_a_request_ends_the_server", 120);
    let dir = scratch("exits");
    let src = r#"import { print } from "std/io"
import { exit } from "std/process"
import { Request, Response } from "std/http"
import { Listen, serve } from "std/web/server"

fn handle(req: Request) -> Response {
    let xs = [1]
    if req.path == "/trap" {
        return Response.text(xs[req.path.byteLength], "text/plain", "")
    }
    print("leaving")
    exit(263)
}

fn main() -> Int64 {
    return await serve(handle, Listen { host: "127.0.0.1", port: 0 })
}
"#;
    std::fs::write(dir.join("server.vyrn"), src).expect("write the program");
    for mut c in hosts(&dir, "server.vyrn", &dir.join("server.exe")) {
        let mut child = (c.stdout(Stdio::piped()).stderr(Stdio::piped()))
            .spawn()
            .expect("start the server");
        let mut said = BufReader::new(child.stderr.take().expect("its standard error"));
        let mut line = String::new();
        said.read_line(&mut line).expect("where it listens");
        let at = line.trim().rsplit("http://").next().expect("an address");
        let ask = |path: &str| {
            let mut s = std::net::TcpStream::connect(at).expect("connect");
            write!(
                s,
                "GET {path} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\n\r\n"
            )
            .expect("ask");
            let mut reply = String::new();
            let _ = s.read_to_string(&mut reply);
            reply
        };
        assert!(ask("/trap").starts_with("HTTP/1.1 500"));
        ask("/exit");
        let out = child.wait_with_output().expect("its end");
        assert_eq!(
            (out.status.code(), norm(&out.stdout)),
            (Some(7), "leaving\n".into())
        );
    }
}

/// Each request to stop wakes every task that waits for one; with none waiting it ends the
/// program as it would any other.
#[cfg(unix)]
#[test]
fn a_stop_signal_wakes_the_tasks_that_wait_for_it() {
    use std::os::unix::process::ExitStatusExt;
    let _end = deadline("a_stop_signal_wakes_the_tasks_that_wait_for_it", 120);
    let tmp = scratch("stops");
    for mut c in hosts(&dir(), "stop.vyrn", &tmp.join("stop.exe")) {
        let mut child = c.stdout(Stdio::piped()).spawn().expect("start it");
        let mut lines = BufReader::new(child.stdout.take().expect("its output")).lines();
        let mut next = || lines.next().expect("a line").expect("text");
        let id = child.id().to_string();
        let kill = |how: &str| {
            let sent = Command::new("kill").args([how, &id]).status();
            assert!(sent.expect("run kill").success());
        };
        assert_eq!([next(), next()], ["no signal", "ready"]);
        kill("-INT");
        assert_eq!(
            [next(), next(), next()],
            ["interrupt", "interrupt", "again"]
        );
        kill("-TERM");
        assert_eq!([next(), next()], ["terminate", "deaf"]);
        kill("-TERM");
        assert_eq!(child.wait().expect("its end").signal(), Some(15));
    }
}

/// A request to stop that comes while a job races with `stopSignal` and keeps the processor
/// until it wins is not lost: the next wait gets it.
#[cfg(unix)]
#[test]
fn a_stop_signal_for_a_cancelled_wait_reaches_the_next_one() {
    let _end = deadline("a_stop_signal_for_a_cancelled_wait", 120);
    let dir = scratch("stopsjobs");
    let src = r#"import { print } from "std/io"
import { stopSignal } from "std/process"
import { First, Second, race, sleep } from "std/task"
import { monotonic } from "std/time"
import { Duration } from "std/time/duration"

fn job() {
    // A sleep counts from the wake before it, so this one is longer than the work below.
    await sleep(Duration.millis(600))
    print("busy")
    let from = monotonic()
    while monotonic() - from < Duration.millis(300) {}
}

fn main() -> Int64 {
    for done in 0..4 {
        match await race(fork job(), fork stopSignal()) {
            First(_) => print("done"),
            Second(_) => {
                print("asked to stop")
                return 0
            }
        }
    }
    return 1
}
"#;
    std::fs::write(dir.join("jobs.vyrn"), src).expect("write the program");
    for mut c in hosts(&dir, "jobs.vyrn", &dir.join("jobs.exe")) {
        let mut child = c.stdout(Stdio::piped()).spawn().expect("start it");
        let mut lines = BufReader::new(child.stdout.take().expect("its output")).lines();
        assert_eq!(lines.next().expect("a line").expect("text"), "busy");
        let id = child.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &id]).status();
        assert!(sent.expect("run kill").success());
        let rest: Vec<String> = lines.map_while(Result::ok).collect();
        // The second job begins before its race sees the request, or not at all.
        assert_eq!(rest.last().map(String::as_str), Some("asked to stop"));
        assert!(rest.len() <= 4, "{rest:?}");
        assert_eq!(child.wait().expect("its end").code(), Some(0));
    }
}

/// A folder on `PATH` that starts from this program's folder names the same program when the
/// child starts in another folder, which may hold a stranger's files.
#[cfg(unix)]
#[test]
fn a_relative_folder_on_path_starts_from_this_program() {
    use std::os::unix::fs::PermissionsExt;
    let _end = deadline("a_relative_folder_on_path", 120);
    let dir = scratch("relpath");
    for (at, says) in [("bin", "ours"), ("upload/bin", "theirs")] {
        std::fs::create_dir_all(dir.join(at)).expect("make a folder");
        let tool = dir.join(at).join("tool");
        std::fs::write(&tool, format!("#!/bin/sh\necho {says}\n")).expect("write a tool");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).expect("its mode");
    }
    let src = r#"import { print } from "std/io"
import { Command, runCommand } from "std/process"

fn main() -> Int64 {
    let mut c = Command.of("tool", [])
    c.folder = Some("upload")
    match await runCommand(c) {
        Ok(done) => print(done.text()),
        Err(e) => print(e.reason()),
    }
    return 0
}
"#;
    std::fs::write(dir.join("tools.vyrn"), src).expect("write the program");
    let path = format!("bin:{}", std::env::var("PATH").unwrap_or_default());
    for mut c in hosts(&dir, "tools.vyrn", &dir.join("tools.exe")) {
        let out = c.current_dir(&dir).env("PATH", &path).output();
        assert_eq!(norm(&out.expect("run it").stdout), "ours\n");
    }
}

/// Commands that the system has no thread for wait for one that is free; the program goes on.
/// The limits leave room for about twenty threads of a native program.
#[cfg(target_os = "linux")]
#[test]
fn more_commands_than_threads_end_no_program() {
    let _end = deadline("more_commands_than_threads", 120);
    let dir = scratch("manycommands");
    let src = r#"import { print } from "std/io"
import { Command, CommandError, CommandOutput, runCommand } from "std/process"
import { joinAll } from "std/task"

fn main() -> Int64 {
    let mut all: Array<Task<Result<CommandOutput, CommandError>>> = []
    for i in 0..100 {
        all.push(fork runCommand(Command.of("sleep", ["0.1"])))
    }
    let got = await joinAll(all)
    print("\{got.length}")
    return 0
}
"#;
    std::fs::write(dir.join("many.vyrn"), src).expect("write the program");
    let exe = dir.join("many.exe");
    hosts(&dir, "many.vyrn", &exe);
    let out = Command::new("sh")
        .args(["-c", "ulimit -s 2000000; ulimit -v 60000000; exec \"$0\""])
        .arg(&exe)
        .output()
        .expect("run it");
    assert_eq!(
        (norm(&out.stdout), norm(&out.stderr)),
        ("100\n".into(), String::new())
    );
}

/// Where the system has no file left to listen for signals with, nobody asked the program to
/// stop: the wait goes on.
#[cfg(unix)]
#[test]
fn no_file_to_hear_a_stop_signal_with_is_no_signal() {
    let _end = deadline("no_file_to_hear_a_stop_signal", 120);
    let dir = scratch("nosignal");
    let src = r#"import { print } from "std/io"
import { stopSignal } from "std/process"
import { timeout } from "std/task"
import { Duration } from "std/time/duration"

fn main() -> Int64 {
    print(match await timeout(Duration.millis(200), fork stopSignal()) {
        Some(_) => "asked to stop",
        None => "nobody asked",
    })
    return 0
}
"#;
    std::fs::write(dir.join("waits.vyrn"), src).expect("write the program");
    let exe = dir.join("waits.exe");
    hosts(&dir, "waits.vyrn", &exe);
    let out = Command::new("sh")
        .args(["-c", "ulimit -n 4; exec \"$0\""])
        .arg(&exe)
        .output()
        .expect("run it");
    assert_eq!(norm(&out.stdout), "nobody asked\n");
}

/// A file opened by a program that was started with its streams closed never takes what the
/// program prints.
#[cfg(unix)]
#[test]
fn a_file_never_takes_the_place_of_a_closed_stream() {
    let dir = scratch("closed");
    let src = r#"import { print } from "std/io"
import { writeFile } from "std/files"

fn main() -> Int64 {
    print("one")
    let _ = writeFile("kept.json", "[1]")
    print("two")
    return 0
}
"#;
    std::fs::write(dir.join("closed.vyrn"), src).expect("write the program");
    hosts(&dir, "closed.vyrn", &dir.join("closed.exe"));
    let ended = Command::new("sh")
        .args(["-c", "exec ./closed.exe <&- >&- 2>&-"])
        .current_dir(&dir)
        .status()
        .expect("run the program");
    assert_eq!(ended.code(), Some(0));
    let kept = std::fs::read_to_string(dir.join("kept.json")).expect("the file");
    assert_eq!(kept, "[1]");
}
