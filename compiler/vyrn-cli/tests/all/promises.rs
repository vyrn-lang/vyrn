//! What a stranger, a full table of files or an odd file name may not break, on both hosts.

use crate::common;
use crate::process::hosts;
use common::*;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// Writes `src` into `dir` and gives its run and its native build, both started in `dir`.
fn both(dir: &Path, src: &str) -> [Command; 2] {
    std::fs::write(dir.join("p.vyrn"), src).expect("write it");
    let mut all = hosts(dir, "p.vyrn", &dir.join("p.exe"));
    for c in &mut all {
        c.current_dir(dir).stdin(Stdio::null());
    }
    all
}

fn said(c: &mut Command) -> String {
    let out = c.output().expect("run it");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    norm(&out.stdout)
}

/// `writeAtomic` keeps the mode of the file it replaces, gives a new file the usual one, and
/// takes a temp that only the owner reads.
#[cfg(unix)]
#[test]
fn an_atomic_write_keeps_who_may_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let _end = deadline("an_atomic_write_keeps_who_may_read", 120);
    let dir = scratch("atomicmode");
    let src = r#"import { writeAtomic } from "std/files/safe-writes"
import { writeFile } from "std/files"
fn main() -> Int64 {
    let _ = writeAtomic("secret.json", "{}")
    let _ = writeAtomic("tool.sh", "{}")
    let _ = writeAtomic("new.json", "{}")
    let _ = writeFile("plain.json", "{}")
    return 0
}
"#;
    let mode = |name: &str| {
        let m = std::fs::metadata(dir.join(name)).expect(name);
        m.permissions().mode() & 0o777
    };
    for mut c in both(&dir, src) {
        for (name, mode) in [("secret.json", 0o600), ("tool.sh", 0o755)] {
            let at = dir.join(name);
            std::fs::write(&at, "old").unwrap();
            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        said(&mut c);
        assert_eq!(mode("secret.json"), 0o600);
        assert_eq!(mode("tool.sh"), 0o755);
        assert_eq!(mode("new.json"), mode("plain.json"));
        for name in ["new.json", "plain.json"] {
            std::fs::remove_file(dir.join(name)).unwrap();
        }
    }
}

/// A name with a newline is one entry, and a name that is not UTF-8 is a String that JSON takes.
#[cfg(target_os = "linux")]
#[test]
fn an_odd_file_name_is_one_entry() {
    use std::os::unix::ffi::OsStrExt;
    let _end = deadline("an_odd_file_name_is_one_entry", 120);
    let dir = scratch("oddnames");
    let odd = dir.join("odd");
    std::fs::create_dir(&odd).unwrap();
    for name in [&b"a\nb"[..], b"bad\xff", b"\xe2\x82", "\u{e9}".as_bytes()] {
        std::fs::write(odd.join(std::ffi::OsStr::from_bytes(name)), "").unwrap();
    }
    let src = r#"import { listDir } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    for e in listDir("odd") ?? [] {
        print(toJson(e.name))
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let out = said(&mut c);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4, "{out}");
        assert!(lines.contains(&r#""a\nb""#), "{out}");
        assert!(lines.contains(&"\"bad\u{fffd}\""), "{out}");
    }
}

/// A program with no file descriptor left still gets random bytes.
#[cfg(target_os = "linux")]
#[test]
fn random_bytes_take_no_file_descriptor() {
    let _end = deadline("random_bytes_take_no_file_descriptor", 120);
    let dir = scratch("norandomfile");
    let src = r#"import { randomBytes } from "std/crypto"
import { print, printError, readLine } from "std/io"
fn main() -> Int64 {
    printError("ready")
    let _ = readLine()
    print("\{randomBytes(600).length}")
    return 0
}
"#;
    extern "C" {
        fn prlimit(pid: i32, what: i32, new: *const [u64; 2], old: *mut [u64; 2]) -> i32;
    }
    const NOFILE: i32 = 7;
    for mut c in both(&dir, src) {
        let mut child = (c.stdin(Stdio::piped()).stdout(Stdio::piped()))
            .stderr(Stdio::piped())
            .spawn()
            .expect("start it");
        let mut ready = [0; 6];
        (child.stderr.as_mut().unwrap().read_exact(&mut ready)).unwrap();
        let none = [3, 3];
        let set = unsafe { prlimit(child.id() as i32, NOFILE, &none, std::ptr::null_mut()) };
        assert_eq!(set, 0);
        child.stdin.take().unwrap().write_all(b"\n").unwrap();
        let mut rest = String::new();
        (child.stdout.take().unwrap().read_to_string(&mut rest)).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(rest, "600\n");
    }
}

/// A timer fires beside a connection that always has something to read.
#[test]
fn a_busy_connection_does_not_stop_the_timers() {
    let _end = deadline("a_busy_connection_does_not_stop", 120);
    let dir = scratch("busysocket");
    let src = r#"import { print } from "std/io"
import { Connection, Listener, NetError, Socket } from "std/sockets"
import { Duration } from "std/time/duration"
import { join, sleep } from "std/task"

let mut slept = false

fn nap() {
    await sleep(Duration.millis(100))
    slept = true
}

/// Reads past the end, where each read ends at once, until the nap is over.
fn busy() -> Result<Bool, NetError> {
    let l = await Listener.open("127.0.0.1", 0)?
    let c = await Connection.open("127.0.0.1", l.port)?
    let s = await l.accept()?
    await c.finish()?
    let n = fork nap()
    for i in 0..2000000 {
        await s.read(64)?
        if slept {
            await join(n)
            return Ok(true)
        }
    }
    return Ok(false)
}

fn main() -> Int64 {
    print("\{await busy() ?? false}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "true\n");
    }
}

/// A child that writes without end is killed and refused, and the program goes on.
#[cfg(unix)]
#[test]
fn a_child_that_writes_without_end_is_stopped() {
    let _end = deadline("a_child_that_writes_without_end", 120);
    let dir = scratch("endless");
    let src = r#"import { print } from "std/io"
import { Command, runCommand } from "std/process"
fn main() -> Int64 {
    match await runCommand(Command.of("yes", [])) {
        Ok(_) => print("ended"),
        Err(e) => print(e.reason()),
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "it wrote more than 256 MiB to one stream\n");
    }
}

/// A database server whose first message is cut short is an error, not the end of the program.
#[test]
fn a_short_message_of_a_database_is_an_error() {
    let _end = deadline("a_short_message_of_a_database", 120);
    let dir = scratch("shortmessage");
    let serve = |asks: bool, answer: &'static [u8]| {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                if asks {
                    let _ = c.read(&mut [0; 4096]);
                }
                let _ = c.write_all(answer);
            }
        });
        port
    };
    let mysql = serve(false, &[2, 0, 0, 0, 255, 1]);
    let postgres = serve(true, b"R\0\0\0\x04\0\0\0\x0b");
    let src = format!(
        r#"import {{ print }} from "std/io"
import {{ MySql }} from "std/database/mysql"
import {{ Postgres }} from "std/database/postgres"
import {{ Database, sql }} from "std/database/sql"
fn refused<D: Database>(db: D) -> Bool {{
    return match await db.query(sql"SELECT 1") {{
        Ok(_) => false,
        Err(_) => true,
    }}
}}
fn main() -> Int64 {{
    print("\{{await refused(MySql.at("mysql://app@127.0.0.1:{mysql}/app"))}}")
    print("\{{await refused(Postgres.at("postgres://app@127.0.0.1:{postgres}/app"))}}")
    return 0
}}
"#
    );
    for mut c in both(&dir, &src) {
        assert_eq!(said(&mut c), "true\ntrue\n");
    }
}

/// A login with a name that has no hash takes the time of one that has.
#[test]
fn the_time_of_a_login_does_not_tell_that_a_name_is_unknown() {
    let _end = deadline("the_time_of_a_login", 120);
    let dir = scratch("logintime");
    let src = r#"import { print } from "std/io"
import { hashPassword, verifyPassword } from "std/password"
import { monotonic } from "std/time"
fn spent(stored: String) -> Int64 {
    let from = monotonic()
    let _ = await verifyPassword("b", stored)
    return (monotonic() - from).toMillis()
}
fn main() -> Int64 {
    let stored = await hashPassword("a")
    print("\{await spent("") * 4 > await spent(stored)}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "true\n");
    }
}

/// A server answers other requests while it hashes a password: the timers of another task are
/// due on both hosts.
#[test]
fn a_password_is_hashed_beside_other_tasks() {
    let _end = deadline("a_password_is_hashed_beside_other_tasks", 120);
    let dir = scratch("loginbeside");
    let src = r#"import { print } from "std/io"
import { hashPassword } from "std/password"
import { cancel, sleep } from "std/task"
import { Duration } from "std/time/duration"
let mut ticks = 0
fn tick() {
    for _ in 0..1000 {
        await sleep(Duration.millis(1))
        ticks = ticks + 1
    }
}
fn main() -> Int64 {
    let other = fork tick()
    let _ = await hashPassword("a")
    print("\{ticks > 5}")
    cancel(other)
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "true\n");
    }
}

/// Both hosts give `Uuid.ordered` a clock finer than a millisecond, and `VYRN_FIXED_TIME` in
/// milliseconds.
#[test]
fn ids_made_one_after_another_sort_in_that_order() {
    let _end = deadline("ids_made_one_after_another_sort", 120);
    let dir = scratch("uuidorder");
    let src = r#"import { print } from "std/io"
import { Uuid } from "std/uuid"
fn main() -> Int64 {
    let first = Uuid.ordered()
    let mut last = first.copy()
    let mut behind = 0
    for _ in 0..10000 {
        let id = Uuid.ordered()
        if id < last {
            behind = behind + 1
        }
        last = id
    }
    print("\{first} \{behind}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let line = said(&mut c);
        let behind: u32 = line.trim().split_once(' ').unwrap().1.parse().unwrap();
        assert!(behind < 2500, "{behind} of 10000 sort before the last one");
        let fixed = said(c.env("VYRN_FIXED_TIME", "1645557742000"));
        assert!(fixed.starts_with("017f22e2-79b0-7000-"), "{fixed}");
    }
}

/// A line that a `LogFile` cannot write is one line on standard error, whatever its path is.
#[test]
fn a_lost_log_line_is_one_line() {
    let _end = deadline("a_lost_log_line_is_one_line", 120);
    let dir = scratch("lostline");
    let src = r#"import { logger, setLogging, Info, LogFile } from "std/log"
fn main() -> Int64 {
    setLogging(Info, LogFile { path: "none/a\n[INFO] b: forged" })
    logger("a").info("lost")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let out = c.output().expect("run it");
        assert_eq!(
            norm(&out.stderr),
            "[INFO] a: lost (cannot find `none/a\\n[INFO] b: forged`)\n"
        );
    }
}

/// Three processes that log to one standard output tear no line. 17 lines of 241 bytes are one
/// more than the buffer's 4096, so the last newline of each buffer is the byte that does not fit.
#[cfg(unix)]
#[test]
fn processes_that_share_standard_output_tear_no_log_line() {
    let _end = deadline("processes_that_share_standard_output", 120);
    let dir = scratch("sharedlog");
    let src = r#"import { logger, setLogging, Info, Stdout } from "std/log"
fn main() -> Int64 {
    setLogging(Info, Stdout)
    let text = "y".repeat(230)
    for _ in 0..40000 {
        logger("a").info(text)
    }
    return 0
}
"#;
    let line = format!("[INFO] a: {}", "y".repeat(230));
    let log = dir.join("shared.log");
    for mut c in both(&dir, src) {
        std::fs::write(&log, "").unwrap();
        let children: Vec<_> = (0..3)
            .map(|_| {
                let to = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
                c.stdout(to).spawn().expect("run it")
            })
            .collect();
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }
        let said = std::fs::read_to_string(&log).unwrap();
        let torn = said.lines().filter(|l| *l != line).count();
        assert_eq!((said.lines().count(), torn), (120000, 0));
    }
}

/// An argument that is not UTF-8 reaches the program as a String that JSON takes.
#[cfg(target_os = "linux")]
#[test]
fn an_argument_that_is_not_utf8_is_a_string() {
    use std::os::unix::ffi::OsStrExt;
    let _end = deadline("an_argument_that_is_not_utf8_is_a_string", 120);
    let dir = scratch("oddargument");
    let src = r#"import { args } from "std/env"
import { print } from "std/io"
fn main() -> Int64 {
    print(toJson(args()))
    return 0
}
"#;
    for mut c in both(&dir, src) {
        c.arg(std::ffi::OsStr::from_bytes(b"a\xffb")).arg("\u{e9}");
        assert_eq!(said(&mut c).trim_end(), "[\"a\u{fffd}b\",\"\u{e9}\"]");
    }
}

const CLI: &str = r#"import { cli } from "std/cli"
import { args } from "std/env"
import { print } from "std/io"
"#;

/// A command line that breaks a `where` of the record or of a field is an issue.
#[test]
fn a_command_line_that_breaks_a_rule_is_an_issue() {
    let _end = deadline("a_command_line_that_breaks_a_rule_is_an_issue", 120);
    let dir = scratch("clirules");
    let src = r#"@cli
type Range = {
    from: Int64,
    to: Int64 where small: value < 100,
    files: Array<String> where some: value.length > 0,
} where ordered: from <= to

fn main() -> Int64 {
    match parseRange(args()) {
        Valid(r) => print("\{r.from} to \{r.to}"),
        Invalid(issues) => {
            for i in issues {
                print("\{i.path}: \{i.rule}")
            }
        }
    }
    return 0
}
"#;
    for (args, want) in [
        (&["--from", "2", "--to", "5", "a"][..], "2 to 5"),
        (&["--from", "5", "--to", "2", "a"], ": Range.ordered"),
        (&["--from", "5", "--to", "200", "a"], "to: Range.to.small"),
        (&["--from", "2", "--to", "5"], "files: Range.files.some"),
    ] {
        for mut c in both(&dir, &format!("{CLI}{src}")) {
            assert_eq!(said(c.args(args)).trim_end(), want, "{args:?}");
        }
    }
}

/// The help's second column starts at one place for names of any letters.
#[test]
fn the_help_of_a_command_keeps_its_columns() {
    let _end = deadline("the_help_of_a_command_keeps_its_columns", 120);
    let dir = scratch("clihelp");
    let src = r#"@cli
type Sizes = {
    /// @1
    höhe: Int64,
    /// @2
    wide: Int64,
}

fn main() -> Int64 {
    print(helpSizes())
    return 0
}
"#;
    for mut c in both(&dir, &format!("{CLI}{src}")) {
        let out = said(&mut c);
        let at: Vec<usize> = out
            .lines()
            .filter_map(|l| l.chars().position(|c| c == '@'))
            .collect();
        assert_eq!(at.len(), 2, "{out}");
        assert_eq!(at[0], at[1], "{out}");
    }
}

/// Two fields that one option would fill are refused: no one could set the second.
#[test]
fn a_command_names_each_option_once() {
    let dir = scratch("clitwice");
    let src = "@cli\ntype Two = { Port: Int64, port: Int64 }\nfn main() -> Int64 { return 0 }\n";
    std::fs::write(dir.join("p.vyrn"), format!("{CLI}{src}")).expect("write it");
    let out = vyrn()
        .args(["check", "p.vyrn"])
        .current_dir(&dir)
        .output()
        .expect("run vyrn check");
    assert!(!out.status.success());
    let errs = norm(&out.stderr) + &norm(&out.stdout);
    assert!(errs.contains("are both `--port`"), "{errs}");
}
