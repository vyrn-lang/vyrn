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

/// A name in any alphabet is the name on the disk: each call about a path takes it.
#[test]
fn a_name_in_any_alphabet_is_the_name_on_the_disk() {
    let _end = deadline("a_name_in_any_alphabet_is_the_name_on_the_disk", 120);
    let dir = scratch("alphabets");
    let src = r#"import {
    createDir, exists, fileInfo, listDir, readFile, removeDir, removeFile, renameFile, writeFile,
} from "std/files"
import { print } from "std/io"
import { FileError } from "std/files"

fn isOk<T>(r: Result<T, FileError>) -> Bool {
    return match r {
        Ok(_) => true,
        Err(_) => false,
    }
}

fn main() -> Int64 {
    let dir = "нотатки"
    print("\{isOk(createDir(dir))} \{isOk(writeFile("\{dir}/一.txt", "one"))}")
    print("\{isOk(renameFile("\{dir}/一.txt", "\{dir}/ž.txt"))}")
    for e in listDir(dir) ?? [] {
        print("\{e.name}: \{readFile("\{dir}/\{e.name}") ?? "nothing"}")
    }
    print("\{isOk(fileInfo("\{dir}/ž.txt"))}")
    print("\{isOk(createDir("\{dir}/ї"))} \{isOk(removeDir("\{dir}/ї"))} \{exists("\{dir}/ї")}")
    print("\{isOk(writeFile("\{dir}/b.txt", ""))} \{isOk(removeFile("\{dir}/b.txt"))}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        let there = dir.join("нотатки");
        let _ = std::fs::remove_dir_all(&there);
        assert_eq!(
            said(&mut c),
            "true true\ntrue\nž.txt: one\ntrue\ntrue true false\ntrue true\n"
        );
        assert_eq!(std::fs::read_to_string(there.join("ž.txt")).unwrap(), "one");
        assert_eq!(std::fs::read_dir(&there).unwrap().count(), 1);
    }
}

/// A file too long for a String or an array is an `Err`, and the program goes on. The file
/// has no content on the disk.
#[cfg(unix)]
#[test]
fn a_file_that_does_not_fit_is_an_error() {
    let _end = deadline("a_file_that_does_not_fit_is_an_error", 120);
    let dir = scratch("hugefile");
    let huge = std::fs::File::create(dir.join("huge.bin")).unwrap();
    huge.set_len(1 << 30).unwrap();
    let src = r#"import { readFileBytes } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    print(match readFileBytes("huge.bin") {
        Ok(b) => "\{b.length}",
        Err(why) => "\{why}",
    })
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "cannot read `huge.bin`\n");
    }
}

/// A listing is given back when it is read, so a server that lists for each request keeps its size.
#[cfg(target_os = "linux")]
#[test]
fn a_listing_keeps_no_memory() {
    let _end = deadline("a_listing_keeps_no_memory", 120);
    let dir = scratch("listmemory");
    std::fs::create_dir(dir.join("many")).unwrap();
    for i in 0..1000 {
        std::fs::write(dir.join(format!("many/{i}-{}", "x".repeat(30))), "").unwrap();
    }
    std::os::unix::fs::symlink("/proc/self", dir.join("self")).unwrap();
    let src = r#"import { listDir, readFile } from "std/files"
import { print } from "std/io"
fn kilobytes() -> Int64 {
    for line in (readFile("self/status") ?? "").split("\n") {
        if line.startsWith("VmRSS:") {
            return Int64.parse(line.replace("VmRSS:", "").replace("kB", "").trim()) ?? 0
        }
    }
    return 0
}
fn list(times: Int64) {
    for _ in 0..times {
        let _ = listDir("many")
    }
}
fn main() -> Int64 {
    list(50)
    let before = kilobytes()
    list(300)
    print("\{before > 0} \{kilobytes() - before < 8000}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "true true\n");
    }
}

/// A program started with its output closed does not print into the files it writes.
#[cfg(unix)]
#[test]
fn a_closed_output_goes_to_no_file() {
    let _end = deadline("a_closed_output_goes_to_no_file", 120);
    let dir = scratch("closedoutput");
    let src = r#"import { writeFile } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    print("printed")
    let _ = writeFile("out.txt", "written")
    return 0
}
"#;
    for c in both(&dir, src) {
        let mut shell = Command::new("sh");
        shell.args(["-c", r#"exec "$0" "$@" >&-"#]);
        shell.arg(c.get_program()).args(c.get_args());
        for (name, value) in c.get_envs() {
            shell.env(name, value.unwrap_or_default());
        }
        said(shell.current_dir(&dir));
        let text = std::fs::read_to_string(dir.join("out.txt")).unwrap();
        assert_eq!(text, "written");
    }
}

/// The C of `calls`, which answer in place of the system's, as a library for `LD_PRELOAD`.
/// `None` on a machine with no clang.
#[cfg(target_os = "linux")]
fn faked(dir: &Path, calls: &str) -> Option<std::path::PathBuf> {
    let found = vyrn_codegen::toolchain::find_clang();
    let clang = require_tools("clang", "CLANG", found)?;
    std::fs::write(dir.join("fake.c"), calls).unwrap();
    let built = Command::new(clang)
        .args(["-shared", "-fPIC", "fake.c", "-ldl", "-o", "fake.so"])
        .current_dir(dir)
        .status();
    assert!(built.expect("run clang").success());
    Some(dir.join("fake.so"))
}

/// A file system that says no types, and a disk that fails in the middle of a listing. An entry
/// has its type on both hosts, and half a listing is an error.
#[cfg(target_os = "linux")]
#[test]
fn a_listing_is_whole_and_says_what_is_a_directory() {
    let _end = deadline("a_listing_is_whole", 120);
    let dir = scratch("oddlisting");
    let fake = r#"#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <string.h>
struct dirent* readdir(DIR* d) {
    struct dirent* (*real)(DIR*) = dlsym(RTLD_NEXT, "readdir");
    struct dirent* e = real(d);
    if (e && !strcmp(e->d_name, "untyped")) e->d_type = DT_UNKNOWN;
    if (e && !strcmp(e->d_name, "broken")) {
        errno = EIO;
        return 0;
    }
    return e;
}
struct dirent64* readdir64(DIR* d) { return (struct dirent64*)readdir(d); }
"#;
    let Some(fake) = faked(&dir, fake) else {
        return;
    };
    for name in ["whole/untyped", "half/broken"] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
    }
    let src = r#"import { listDir } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    for folder in ["whole", "half"] {
        print(match listDir(folder) {
            Ok(all) => String.join(all.map(e -> "\{e.name} \{e.isDir}"), ", "),
            Err(why) => "\{why}",
        })
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        c.env("LD_PRELOAD", &fake);
        assert_eq!(said(&mut c), "untyped true\ncannot list `half`\n");
    }
}

/// A file from before 1970, as an archive can hold one, has the same time on both hosts.
#[test]
fn a_file_from_before_1970_has_one_time() {
    let _end = deadline("a_file_from_before_1970_has_one_time", 120);
    let dir = scratch("oldfile");
    let file = std::fs::File::create(dir.join("old.txt")).unwrap();
    let day = std::time::Duration::from_secs(86_400);
    file.set_modified(std::time::UNIX_EPOCH - day).unwrap();
    let src = r#"import { fileInfo } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    print(match fileInfo("old.txt") {
        Ok(info) => "\{info.modifiedMs}",
        Err(why) => "\{why}",
    })
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "0\n");
    }
}

/// `writeAtomic` keeps the owner and the group of the file too. Only root can give a file away.
#[cfg(unix)]
#[test]
fn an_atomic_write_keeps_the_owner_of_the_file() {
    use std::os::unix::fs::{chown, MetadataExt};
    let _end = deadline("an_atomic_write_keeps_the_owner", 120);
    let dir = scratch("atomicowner");
    let at = dir.join("secret.json");
    std::fs::write(&at, "old").unwrap();
    if chown(&at, Some(1), Some(1)).is_err() {
        eprintln!("NOTE: not root, so who owns a saved file is not tested");
        return;
    }
    let src = r#"import { writeAtomic } from "std/files/safe-writes"
fn main() -> Int64 {
    let _ = writeAtomic("secret.json", "{}")
    return 0
}
"#;
    for mut c in both(&dir, src) {
        chown(&at, Some(1), Some(1)).unwrap();
        said(&mut c);
        let now = std::fs::metadata(&at).unwrap();
        assert_eq!((now.uid(), now.gid(), now.size()), (1, 1, 2));
    }
}

/// Who may write in the directory puts a link in the place of the temp while it is written. The
/// file that the link names keeps its mode.
#[cfg(unix)]
#[test]
fn an_atomic_write_changes_no_other_file() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let _end = deadline("an_atomic_write_changes_no_other_file", 120);
    let dir = scratch("atomiclink");
    let victim = dir.join("victim.txt");
    let open = dir.join("open");
    std::fs::create_dir(&open).unwrap();
    let src = r#"import { writeAtomic } from "std/files/safe-writes"
fn main() -> Int64 {
    let _ = writeAtomic("open/a.txt", "x".repeat(300000000))
    return 0
}
"#;
    for mut c in both(&dir, src) {
        std::fs::write(&victim, "private").unwrap();
        std::fs::set_permissions(&victim, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = open.join("link");
        symlink(&victim, &link).unwrap();
        let mut child = c.spawn().expect("start it");
        let mut swapped = false;
        while !swapped && child.try_wait().unwrap().is_none() {
            swapped = (std::fs::read_dir(&open).unwrap().flatten())
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
                .any(|e| std::fs::rename(&link, e.path()).is_ok());
        }
        child.wait().unwrap();
        assert!(swapped, "the temp was never seen");
        let mode = std::fs::metadata(&victim).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_file(open.join("a.txt")).unwrap();
    }
}

/// A save that has to survive a power cut flushes the temp and the directory, here and in another.
#[test]
fn a_durable_save_flushes_its_directory() {
    let _end = deadline("a_durable_save_flushes_its_directory", 120);
    let dir = scratch("durable");
    std::fs::create_dir(dir.join("in")).unwrap();
    let src = r#"import { writeAtomic } from "std/files/safe-writes"
import { readFile } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    for path in ["a.json", "in/a.json"] {
        print(match writeAtomic(path, "{}", durable: true) {
            Ok(_) => readFile(path) ?? "gone",
            Err(why) => "\{why}",
        })
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "{}\n{}\n");
    }
}

/// A copy may be read and run by whom the original may, and a file that was there keeps its mode.
#[cfg(unix)]
#[test]
fn a_copy_keeps_who_may_read_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let _end = deadline("a_copy_keeps_who_may_read_the_file", 120);
    let dir = scratch("copymode");
    let src = r#"import { copyFile } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    for to in ["secret.copy", "there.copy", "no/such.copy"] {
        print(match copyFile("secret", to) {
            Ok(_) => "copied",
            Err(why) => "\{why}",
        })
    }
    let _ = copyFile("tool", "tool.copy")
    print(match copyFile("none", "none.copy") {
        Ok(_) => "copied",
        Err(why) => "\{why}",
    })
    return 0
}
"#;
    let files = [("secret", 0o600), ("tool", 0o755), ("there.copy", 0o644)];
    for mut c in both(&dir, src) {
        for (name, mode) in files {
            let at = dir.join(name);
            std::fs::write(&at, name).unwrap();
            std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        assert_eq!(
            said(&mut c),
            "copied\ncopied\ncannot find `no/such.copy`\ncannot find `none`\n"
        );
        for (name, mode) in [
            ("secret.copy", 0o600),
            ("tool.copy", 0o755),
            ("there.copy", 0o644),
        ] {
            let at = dir.join(name);
            // The mask of the test takes the same from both.
            let now = std::fs::metadata(&at).unwrap().permissions().mode() & 0o777;
            assert_eq!(now & 0o700, mode & 0o700, "{name}");
            assert_eq!(now & !mode, 0, "{name}");
            std::fs::remove_file(at).unwrap();
        }
    }
}

/// A path with a NUL is the same error on both hosts.
#[test]
fn a_rename_to_a_path_with_a_nul_is_one_error() {
    let _end = deadline("a_rename_to_a_path_with_a_nul", 120);
    let dir = scratch("nulname");
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    let src = r#"import { renameFile } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    print(match renameFile("a.txt", "b\u{0}c") {
        Ok(_) => "renamed",
        Err(why) => "\{why}".substring(0, 12),
    })
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "cannot write\n");
    }
}

/// A disk that says only at the close that it is full. The write is an error, and a save leaves
/// the old file.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_close_is_a_failed_write() {
    let _end = deadline("a_failed_close_is_a_failed_write", 120);
    let dir = scratch("failedclose");
    let fake = r#"#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int close(int fd) {
    int (*real)(int) = dlsym(RTLD_NEXT, "close");
    char link[40], path[4096] = "";
    snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
    ssize_t n = readlink(link, path, sizeof path - 1);
    int closed = real(fd);
    if (n < 0 || !strstr(path, "/full/")) return closed;
    errno = ENOSPC;
    return -1;
}
"#;
    let Some(fake) = faked(&dir, fake) else {
        return;
    };
    std::fs::create_dir(dir.join("full")).unwrap();
    let src = r#"import { writeAtomic } from "std/files/safe-writes"
import { writeFile } from "std/files"
import { print } from "std/io"
fn main() -> Int64 {
    for done in [writeFile("full/a.txt", "new"), writeAtomic("full/b.txt", "new")] {
        print(match done {
            Ok(_) => "written",
            Err(why) => "\{why}",
        })
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        std::fs::write(dir.join("full/b.txt"), "old").unwrap();
        c.env("LD_PRELOAD", &fake);
        let want = "cannot write `full/a.txt`\ncannot write `full/b.txt`\n";
        assert_eq!(said(&mut c), want);
        assert_eq!(std::fs::read(dir.join("full/b.txt")).unwrap(), b"old");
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
    // No name of a file on Windows holds a line break.
    let why = if cfg!(windows) { "write" } else { "find" };
    for mut c in both(&dir, src) {
        let out = c.output().expect("run it");
        assert_eq!(
            norm(&out.stderr),
            format!("[INFO] a: lost (cannot {why} `none/a\\n[INFO] b: forged`)\n")
        );
    }
}

/// A path that is too long for the system is refused, and none of its directories is made.
/// A native program on Windows takes the fewest characters, 247, and `vyrn run` 32,767.
#[test]
fn a_directory_of_a_path_that_is_too_long_is_refused() {
    let _end = deadline("a_directory_of_a_path_that_is_too_long", 120);
    let dir = scratch("longpath");
    let src = r#"import { print } from "std/io"
import { createDir, exists } from "std/files"
fn main() -> Int64 {
    for parts in [20000, 100000] {
        let made = createDir("deep/" + "a/".repeat(parts)).isSuccess()
        print("\{made} \{exists("deep")}")
    }
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "false false\nfalse false\n");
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

/// A release may fork a task while its own task is cancelled: that task waits for tasks of its
/// own and runs to its end.
#[test]
fn a_task_that_a_release_forks_runs_to_its_end() {
    let _end = deadline("a_task_that_a_release_forks", 120);
    let dir = scratch("releaseforks");
    let src = r#"import { print } from "std/io"
import { Duration } from "std/time/duration"
import { sleep, timeout } from "std/task"

type Guard = { what: String }

impl Owned for Guard {
    fn release(consume self) {
        let _ = fork goodbye(self.what.copy())
    }
}

fn goodbye(what: String) -> Int64 {
    await timeout(Duration.seconds(5), fork sleep(Duration.millis(1)))
    print("\{what} is closed")
    return 0
}

fn slow() -> Int64 {
    let g = Guard { what: "the door" }
    await sleep(Duration.seconds(5))
    return g.what.byteLength
}

fn main() -> Int64 {
    await timeout(Duration.millis(1), fork slow())
    return 0
}
"#;
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "the door is closed\n");
    }
}

/// Its door closes, a kept connection and a handler in the middle of its work end, and another
/// server of the program answers on.
#[test]
fn a_cancelled_server_holds_no_program_open() {
    let _end = deadline("a_cancelled_server_holds_no_program_open", 60);
    let src = r#"import { Duration } from "std/time/duration"
import { fetchText } from "std/fetch"
import { Request, Response } from "std/http"
import { print } from "std/io"
import { Connection, Listener } from "std/sockets"
import { cancel, sleep } from "std/task"
import { Listen, serve } from "std/web/server"

fn page(req: Request) -> Response {
    if req.path == "/slow" { await sleep(Duration.seconds(50)) }
    return Response.text(200, "text/plain", "hi")
}

fn serving(port: Int64) -> Int64 {
    return await serve(page, Listen { host: "127.0.0.1", port: port })
}

fn freePort() -> Int64 {
    let Ok(l) = await Listener.open("127.0.0.1", 0) else { return 0 }
    return l.port
}

fn asked(port: Int64, path: String) -> String {
    return await fetchText("http://127.0.0.1:\{port}\{path}") ?? "nothing"
}

fn main() -> Int64 {
    let one = await freePort()
    let first = fork serving(one)
    await sleep(Duration.millis(20))
    let two = await freePort()
    let second = fork serving(two)
    await sleep(Duration.millis(20))
    let slow = fork asked(one, "/slow")
    print("\{await asked(one, "/")} \{await asked(two, "/")}")
    cancel(first)
    await sleep(Duration.millis(100))
    let door = match await Connection.open("127.0.0.1", one) {
        Ok(_) => "open",
        Err(_) => "closed",
    }
    print("\{door} \{await asked(two, "/")}")
    cancel(slow)
    cancel(second)
    return 0
}
"#;
    let dir = scratch("cancelledserver");
    for mut c in both(&dir, src) {
        assert_eq!(said(&mut c), "hi hi\nclosed hi\n");
    }
}
