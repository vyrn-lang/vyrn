//! `vyrn repl`, fed a list of entries on standard input as a pipe feeds it.

use crate::common::{norm, scratch, vyrn};
use std::io::Write;
use std::process::Stdio;

/// What `entries` print, standard error among standard output as it was written, then the
/// exit code.
fn session(dir: &std::path::Path, entries: &str) -> String {
    let out = dir.join("out");
    let file = std::fs::File::create(&out).unwrap();
    let mut child = (vyrn().arg("repl").current_dir(dir))
        .stdin(Stdio::piped())
        .stderr(file.try_clone().unwrap())
        .stdout(file)
        .spawn()
        .expect("vyrn starts");
    let mut to = child.stdin.take().unwrap();
    to.write_all(entries.as_bytes()).unwrap();
    drop(to);
    let code = child.wait().unwrap().code().unwrap();
    format!("{}exit {code}\n", norm(&std::fs::read(&out).unwrap()))
}

fn says(entries: &str, want: &str) {
    let dir = scratch("repl");
    assert_eq!(session(&dir, entries), want, "{entries}");
}

#[test]
fn an_entry_reads_and_writes_what_the_entries_before_it_made() {
    says(
        r#"let mut total = 1
total += 41
total
total / 2
it + 1
fn twice(n: Int64) -> Int64 {
    return n * 2
}
twice(it)
let mut names = ["a", "b"]
names.push("c\{total}")
names
for n in names { print(n) }
let kept = names
kept.length
"a" + kept[2]
"#,
        r#"42
21
22
44
["a", "b", "c42"]
a
b
c42
3
"ac42"
exit 0
"#,
    );
}

#[test]
fn a_function_value_runs_in_the_entries_after_it() {
    says(
        r#"let mark = "-"
let shown = (n: Int64) -> "\{n}" + mark.copy()
shown(4)
fn apply(f: fn(Int64) -> String) -> String { return f(9) }
apply(shown)
let all = [shown.copy(), (n: Int64) -> "last"]
for f in all { print(f(7)) }
[1, 2].map(shown)
shown
"#,
        r#""4-"
"9-"
7-
last
["1-", "2-"]
<function>
exit 0
"#,
    );
}

#[test]
fn an_any_value_keeps_its_type_when_another_enters() {
    says(
        r#"protocol Area { fn area(read self) -> Int64 }
type Square = { side: Int64 }
type Box = { w: Int64, h: Int64 }
impl Area for Square { fn area(read self) -> Int64 { return self.side * self.side } }
impl Area for Box { fn area(read self) -> Int64 { return self.w * self.h } }
let mut shapes: Array<any Area> = [Square { side: 3 }]
shapes.push(Box { w: 2, h: 5 })
shapes[0].area()
shapes[1].area()
"#,
        "9\n10\nexit 0\n",
    );
}

#[test]
fn a_map_takes_keys_of_a_type_the_session_declares() {
    says(
        r#"type P = { a: Int64 }
let mut m: Map<P, Int64> = [:]
m[P { a: 1 }] = 7
m[P { a: 1 }]
let mut deep: Array<Map<P, String>> = []
deep.push([P { a: 2 }: "two"])
deep[0][P { a: 2 }]
P { a: 1 } == P { a: 1 }
"#,
        "Some(7)\nSome(\"two\")\ntrue\nexit 0\n",
    );
}

#[test]
fn a_declaration_replaces_the_one_of_its_name() {
    says(
        r#"fn f() -> Int64 { return 1 }
fn g() -> Int64 { return f() + 1 }
g()
fn f() -> Int64 { return 10 }
g()
type P = { a: Int64 }
let p = P { a: 1 }
let q = 5
type P = { a: String }
p
q
let q = "text"
q
fn f() -> String { return "" }
g()
"#,
        r#"2
11
forgets `p`
error: 10:1: unknown variable `p`
5
"text"
error: 2:27: `+` concatenates two Strings, found String and Int64
11
exit 1
"#,
    );
}

#[test]
fn a_refused_or_failed_entry_leaves_the_session_as_it_was() {
    says(
        r#"let mut xs = [1, 2]
let y: String = 4
y
xs[7]
xs.push(3)
xs
let (a, b) = (1, 2)
fn main() -> Int64 { return 0 }
xs.length
"#,
        r#"error: 2:5: `y` declared String but initializer is Int64
error: 3:1: unknown variable `y`
error: array index 7 out of bounds
[1, 2, 3]
error: a `let` with a pattern makes no variable here: bind the whole value, then each part
error: each entry runs as `main`: give the function another name
3
exit 1
"#,
    );
}

#[test]
fn an_entry_waits_for_a_task_and_a_failed_one_leaves_none() {
    says(
        r#"import { Duration } from "std/time/duration"
import { sleep } from "std/task"
fn slow(n: Int64) -> Int64 {
    await sleep(Duration.millis(1))
    return n + 1
}
await slow(1)
let t = fork slow(2)
await slow(it)
"#,
        "2\nerror: `Task<Int64>` may not be module state: it holds a `Scoped` value, which stays in \
         the scope that made it, and module state outlives every scope\n3\nexit 1\n",
    );
}

#[test]
fn commands_show_save_and_load_the_session() {
    let dir = scratch("repl-files");
    std::fs::write(
        dir.join("lib.vyrn"),
        "import { twice } from \"./sub\"\nfn four(n: Int64) -> Int64 { return twice(twice(n)) }\n\
         fn main() -> Int64 { return 3 }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("sub.vyrn"),
        "export fn twice(n: Int64) -> Int64 { return n * 2 }\n",
    )
    .unwrap();
    let got = session(
        &dir,
        r#":load lib.vyrn
let mut n = four(2)
if n > 1 {
n += 1
}
:type "\{n}"
:variables
:save kept.vyrn
:reset
n
:nothing
:quit
n
"#,
    );
    assert_eq!(
        got,
        "String\nlet mut n: Int64\nerror: 1:1: unknown variable `n`\n\
         error: no command `:nothing`; `:help` lists them\nexit 1\n"
    );
    assert_eq!(
        norm(&std::fs::read(dir.join("kept.vyrn")).unwrap()),
        r#"import { print } from "std/io"

import { twice } from "./sub"

fn four(n: Int64) -> Int64 { return twice(twice(n)) }

fn main() -> Int64 {
    let mut n = four(2)
    if n > 1 {
        n += 1
    }
    return 0
}
"#
    );
    let run = vyrn()
        .args(["run", "kept.vyrn"])
        .current_dir(&*dir)
        .status();
    assert!(run.unwrap().success());
}

/// A session at a pseudo-terminal, as a person holds one.
#[cfg(unix)]
mod terminal {
    use super::*;
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::Child;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    /// Long past any answer; a session that says nothing fails instead of hanging.
    const PATIENCE: Duration = Duration::from_secs(60);

    #[link(name = "util")]
    extern "C" {
        fn openpty(
            ours: *mut i32,
            theirs: *mut i32,
            name: *mut u8,
            modes: *mut u8,
            size: *mut u8,
        ) -> i32;
        fn login_tty(fd: i32) -> i32;
    }

    struct Terminal {
        child: Child,
        to: File,
        from: Receiver<Vec<u8>>,
        /// What the session wrote and no [`Terminal::sees`] took yet.
        text: String,
    }

    impl Terminal {
        fn new(home: &Path) -> Terminal {
            let (mut ours, mut theirs) = (0, 0);
            let none = std::ptr::null_mut();
            // SAFETY: both numbers are written before they are read, and the rest is absent.
            let made = unsafe { openpty(&mut ours, &mut theirs, none, none, none) };
            assert_eq!(made, 0, "a pseudo-terminal opens");
            // SAFETY: `openpty` handed over both descriptors, and nothing else closes them.
            let (to, theirs) = unsafe { (File::from_raw_fd(ours), File::from_raw_fd(theirs)) };
            let fd = theirs.as_raw_fd();
            let mut run = vyrn();
            run.arg("repl").current_dir(home).env("TERM", "xterm");
            run.env("HOME", home).env_remove("USERPROFILE");
            // SAFETY: `login_tty` makes the terminal the child's own and calls nothing that a
            // child of `fork` may not.
            unsafe {
                run.pre_exec(move || match login_tty(fd) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
            let child = run.spawn().expect("vyrn starts");
            let mut read = to.try_clone().unwrap();
            let (tx, from) = channel();
            std::thread::spawn(move || {
                let mut buf = [0; 4096];
                while let Ok(n @ 1..) = read.read(&mut buf) {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            });
            let text = String::new();
            Terminal {
                child,
                to,
                from,
                text,
            }
        }

        fn types(&mut self, keys: &str) {
            self.to.write_all(keys.as_bytes()).unwrap();
        }

        /// Waits for `want`, and forgets what came up to its end.
        fn sees(&mut self, want: &str) {
            let until = Instant::now() + PATIENCE;
            loop {
                if let Some(at) = self.text.find(want) {
                    self.text.drain(..at + want.len());
                    return;
                }
                let left = until.saturating_duration_since(Instant::now());
                match self.from.recv_timeout(left) {
                    Ok(more) => self.text += &String::from_utf8_lossy(&more),
                    Err(_) => panic!("no `{want}` in {:?}", self.text),
                }
            }
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[test]
    fn the_history_holds_the_entry_that_a_killed_session_ran() {
        let home = scratch("repl-history");
        let mut t = Terminal::new(&home);
        t.sees("1> ");
        t.types("40 + 2\r");
        t.sees("\r\n42\r\n");
        t.sees("2> ");
        t.types("while true { }\r");
        let (until, mut kept) = (Instant::now() + PATIENCE, String::new());
        while kept != "#V2\n40 + 2\nwhile true { }\n" {
            assert!(Instant::now() < until, "the history is {kept:?}");
            std::thread::sleep(Duration::from_millis(5));
            kept = std::fs::read_to_string(home.join(".vyrn/repl-history")).unwrap();
        }
        t.child.kill().unwrap();
        t.child.wait().unwrap();
        let mut t = Terminal::new(&home);
        t.sees("1> ");
        t.types("\x1b[A\x1b[A\r");
        t.sees("\r\n42\r\n");
    }

    #[test]
    fn ctrl_c_ends_an_entry_that_waits_and_keeps_the_session() {
        let home = scratch("repl-stop");
        let mut t = Terminal::new(&home);
        t.sees("1> ");
        t.types("import { Duration } from \"std/time/duration\"\r");
        t.sees("2> ");
        t.types("import { sleep } from \"std/task\"\r");
        t.sees("3> ");
        t.types("let kept = 40\r");
        t.sees("4> ");
        for (line, entry) in [
            (4, "await sleep(Duration.minutes(1))"),
            (5, "if true { print(\"sh\" + \"own\") while true { } }"),
            (6, "await sleep(Duration.minutes(1))"),
        ] {
            t.types(&format!("{entry}\r"));
            t.sees(if line == 5 { "\r\nshown\r\n" } else { "\r\n" });
            // Long enough for the entry to run; before that the stop ends it as well.
            std::thread::sleep(Duration::from_millis(300));
            t.types("\x03");
            t.sees("stopped\r\n");
            t.sees(&format!("{}> ", line + 1));
        }
        t.types("await sleep(Duration.millis(1))\r");
        t.sees("8> ");
        t.types("kept + 2\r");
        t.sees("\r\n42\r\n");
    }
}

/// An entry that only reads a value writes no type, so what the value's type calls links by
/// the session's own.
#[test]
fn a_value_of_an_earlier_entry_brings_what_its_type_calls() {
    says(
        "let x = 1.5\nx\nlet mut m: Map<String, Int64> = [:]\nm[\"a\"] = 7\nm[\"a\"]\n\
         let y: Float32 = 2.5\ny\n",
        "1.5\nSome(7)\n2.5\nexit 0\n",
    );
}
