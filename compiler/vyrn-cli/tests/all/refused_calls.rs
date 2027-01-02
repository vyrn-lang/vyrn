//! A system that refuses a call: a disk is full, a program has no file or thread left, a
//! connection breaks. Each program of `tests/refused-calls` runs with the first call of a kind
//! refused, then the second, and so on, under `vyrn run` and as a native program. It tests itself
//! what it was told: an `Ok` is true, and an `Err` left what was there. So it ends with 0, and a
//! failure it did not hear of, a wrong `Ok`, a crash or a wait for ever is the fault.

use crate::common::*;
use crate::process::hosts;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What is known to be wrong, as the program, the host and the call: the hosts stop the program,
/// or lose a command's output, where they should answer with an error. A row that is right again
/// fails the test, so that whoever mends it takes the row out.
const KNOWN: &[(&str, &str, &str)] = &[
    ("programs", "engine", "read"),
    ("programs", "engine", "thread"),
    ("programs", "native", "read"),
    ("programs", "native", "thread"),
    ("server", "native", "epoll_ctl"),
    ("sockets", "engine", "connect"),
    ("sockets", "engine", "socket"),
    ("sockets", "native", "connect"),
    ("sockets", "native", "epoll"),
    ("sockets", "native", "epoll_ctl"),
    ("sockets", "native", "socket"),
];

/// How long a program may take. Each is done in well under a second.
const LIMIT: Duration = Duration::from_secs(20);

/// The library that refuses. `None` on a machine with no clang.
fn library(dir: &Path) -> Option<PathBuf> {
    let found = vyrn_codegen::toolchain::find_clang();
    let clang = require_tools("clang", "CLANG", found)?;
    let out = dir.join("refused.so");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/refused_calls.c");
    let built = Command::new(clang)
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .args([&out, &source])
        .args(["-ldl", "-lpthread"])
        .status();
    assert!(built.expect("run clang").success());
    Some(out)
}

/// Runs `c` in an empty `dir` and says what it did wrong, or `None`.
fn fault(c: &mut Command, dir: &Path) -> Option<String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let (out, err) = (dir.join("out"), dir.join("err"));
    let to = |p: &Path| Stdio::from(std::fs::File::create(p).unwrap());
    c.stdin(Stdio::null()).stdout(to(&out)).stderr(to(&err));
    let mut child = c.spawn().expect("start it");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("its end") {
            break status;
        }
        if begun.elapsed() > LIMIT {
            child.kill().expect("stop it");
            child.wait().expect("its end");
            return Some(format!("still ran after {LIMIT:?}"));
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let said = norm(&std::fs::read(&err).unwrap());
    (!status.success()).then(|| format!("{status}: {}", said.trim()))
}

/// Runs the program `name` on `host` with each of its calls refused in turn, and returns what went
/// wrong and is not known.
fn all_refused(c: &Command, fake: &Path, dir: &Path, (name, host): (&str, &str)) -> Vec<String> {
    let (at, inside) = (dir.join("calls"), dir.join("work"));
    let run = |call: &str, turn: usize| {
        let mut c = again(c);
        c.current_dir(&inside)
            .env("LD_PRELOAD", fake)
            .env("REFUSED_CALL", call)
            .env("REFUSED_TURN", turn.to_string())
            .env("REFUSED_AT", &at);
        fault(&mut c, &inside)
    };
    assert_eq!(run("", 0), None, "{name}, {host}, with no call refused");
    let mut counts = BTreeMap::new();
    for call in std::fs::read_to_string(&at).expect("a call").lines() {
        *counts.entry(call.to_string()).or_insert(0) += 1;
    }
    let mut wrong = Vec::new();
    for (call, count) in &counts {
        let found: Vec<String> = (1..=*count)
            .filter_map(|k| Some(format!("{name}, {host}, {call} {k}: {}", run(call, k)?)))
            .collect();
        // VYRN_REFUSED asks for everything that is wrong.
        if std::env::var("VYRN_REFUSED").is_ok() || !KNOWN.contains(&(name, host, call)) {
            wrong.extend(found);
        } else if found.is_empty() {
            wrong.push(format!(
                "{name}, {host}, {call}: right again, take it out of KNOWN"
            ));
        }
    }
    wrong
}

/// `c` once more.
fn again(c: &Command) -> Command {
    let mut to = Command::new(c.get_program());
    to.args(c.get_args());
    for (k, v) in c.get_envs() {
        match v {
            Some(v) => to.env(k, v),
            None => to.env_remove(k),
        };
    }
    to
}

/// Every call of the program `name`, on both hosts.
fn every_call(name: &str) {
    let dir = scratch(&format!("refused-{name}"));
    let Some(fake) = library(&dir) else {
        return;
    };
    let programs = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/refused-calls");
    let source = programs.join(format!("{name}.vyrn"));
    let both = hosts(&programs, source.to_str().unwrap(), &dir.join("native.exe"));
    let mut wrong = Vec::new();
    for (host, c) in ["engine", "native"].into_iter().zip(&both) {
        let place = dir.join(host);
        std::fs::create_dir_all(&place).unwrap();
        wrong.extend(all_refused(c, &fake, &place, (name, host)));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_file_is_whole_or_an_error() {
    every_call("files");
}

#[test]
fn a_log_line_is_whole() {
    every_call("logs");
}

#[test]
fn a_command_s_output_is_whole_or_an_error() {
    every_call("programs");
}

#[test]
fn a_server_outlives_a_refused_call() {
    every_call("server");
}

#[test]
fn a_listener_outlives_a_refused_call() {
    every_call("sockets");
}

#[test]
fn a_loop_runs_without_the_threads_it_asked_for() {
    every_call("threads");
}
