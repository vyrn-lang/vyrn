//! Which files a program reaches, on both hosts: every one, or those of the folder that `--dir`
//! locks it into.

use crate::common;
use common::*;
use std::path::Path;
use std::process::{Command, Output};

/// The output of `p.vyrn`, which is `src`, under `vyrn run` and as a native program: each in a
/// new directory `tag` that `fill` fills, started there and locked into the folder `lock`, if any.
fn both(tag: &str, src: &str, lock: Option<&str>, fill: impl Fn(&Path)) -> Ran {
    let dir = scratch(tag);
    let program = dir.join("p.vyrn");
    std::fs::write(&program, src).expect("write it");
    let lock: Vec<&str> = lock.map_or(vec![], |lock| vec!["--dir", lock]);
    let exe = dir.join("p.exe");
    let built = (vyrn().arg("build").args(&lock).arg(&program))
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let mut engine = vyrn();
    engine.arg("run").args(&lock).arg(&program);
    let mut native = Command::new(&exe);
    let all = [("engine", &mut engine), ("native", &mut native)].map(|(name, c)| {
        let home = dir.join(name);
        std::fs::create_dir_all(home.join("in")).unwrap();
        std::fs::create_dir(home.join("out")).unwrap();
        fill(&home);
        (c.arg(&home).current_dir(&home).output()).expect("run it")
    });
    Ran { all, dir }
}

/// What a program did on both hosts, and the directory that holds the two it ran in.
struct Ran {
    all: [Output; 2],
    dir: Scratch,
}

impl Ran {
    /// `out` holds on both hosts the one file that it had before the run.
    fn left_outside_alone(&self) {
        for host in ["engine", "native"] {
            let out = std::fs::read_dir(self.dir.join(host).join("out")).unwrap();
            assert_eq!(out.count(), 1, "something was made outside");
        }
    }
}

/// What both printed, which is the same.
fn said(ran: &Ran) -> String {
    let [engine, native] = (ran.all.each_ref()).map(|out| {
        assert!(out.status.success(), "{}", norm(&out.stderr));
        norm(&out.stdout)
    });
    assert_eq!(engine, native);
    engine
}

/// Prints what becomes of each `path`: what it holds, or why it does not open. `HERE` stands for
/// the directory the program starts in.
fn reads(paths: &[&str]) -> String {
    let paths: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
    format!(
        r#"import {{ readFile }} from "std/files"
import {{ args }} from "std/env"
import {{ print }} from "std/io"

fn main() -> Int64 {{
    for path in [{}] {{
        let at = path.replace("HERE", args()[0])
        match readFile(at) {{
            Ok(text) => print("\{{path}}: \{{text}}"),
            Err(why) => print("\{{path}}: \{{"\{{why}}".replace(at, "it")}}"),
        }}
    }}
    return 0
}}
"#,
        paths.join(", ")
    )
}

fn two_files(home: &Path) {
    std::fs::write(home.join("in/a.txt"), "a").unwrap();
    std::fs::write(home.join("out/b.txt"), "b").unwrap();
}

/// A program opens a path from the root of the system and one that goes up.
#[test]
fn a_program_opens_any_path() {
    let _end = deadline("a_program_opens_any_path", 120);
    let src = reads(&[
        "in/a.txt",
        "HERE/out/b.txt",
        "in/../../none/b.txt",
        "in/../out/b.txt",
    ]);
    assert_eq!(
        said(&both("anypath", &src, None, two_files)),
        "in/a.txt: a\nHERE/out/b.txt: b\nin/../../none/b.txt: cannot find `it`\n\
         in/../out/b.txt: b\n"
    );
}

/// `--dir` leaves a program the files of its folder, by any path, and refuses the rest. Nothing
/// says whether a file outside exists.
#[test]
fn a_locked_program_reads_its_folder_alone() {
    let _end = deadline("a_locked_program_reads_its_folder_alone", 120);
    let paths = [
        "in/a.txt",
        "HERE/in/a.txt",
        "out/../in/a.txt",
        "in/none.txt",
        "out/b.txt",
        "out/none.txt",
        "HERE/out/b.txt",
        "in/../out/b.txt",
        "..",
        "HERE/inner.txt",
    ];
    let text = said(&both("lockedreads", &reads(&paths), Some("in"), |home| {
        two_files(home);
        std::fs::write(home.join("inner.txt"), "c").unwrap();
    }));
    let outside = "`it` is outside the folder this program is locked into";
    let says = [
        "a",
        "a",
        "a",
        "cannot find `it`",
        outside,
        outside,
        outside,
        outside,
        outside,
        outside,
    ];
    let expected: String = (paths.iter().zip(says))
        .map(|(p, says)| format!("{p}: {says}\n"))
        .collect();
    assert_eq!(text, expected);
}

/// A link leads no locked program out: not one to a file, to a folder, or to a file that a write
/// would create.
#[cfg(unix)]
#[test]
fn a_link_leads_no_locked_program_out() {
    use std::os::unix::fs::symlink;
    let _end = deadline("a_link_leads_no_locked_program_out", 120);
    let src = r#"import { copyFile, createDir, exists, listDir, readFile, writeFile } from "std/files"
import { print } from "std/io"
import { FileError } from "std/files"

fn isOk<T>(r: Result<T, FileError>) -> Bool {
    return match r {
        Ok(_) => true,
        Err(_) => false,
    }
}

fn main() -> Int64 {
    print("\{readFile("in/good") ?? "no"} \{readFile("in/file") ?? "no"}")
    print("\{readFile("in/folder/b.txt") ?? "no"} \{exists("in/folder/b.txt")}")
    print("\{isOk(listDir("in/folder"))} \{isOk(createDir("in/folder/new"))}")
    print("\{isOk(writeFile("in/nothing", "x"))} \{isOk(writeFile("in/folder/c", "x"))}")
    print("\{isOk(copyFile("in/a.txt", "in/folder/d"))} \{isOk(createDir("in/nothing"))}")
    return 0
}
"#;
    let ran = both("lockedlinks", src, Some("in"), |home| {
        two_files(home);
        symlink("a.txt", home.join("in/good")).unwrap();
        symlink("../out/b.txt", home.join("in/file")).unwrap();
        symlink("../out", home.join("in/folder")).unwrap();
        symlink("../out/made", home.join("in/nothing")).unwrap();
    });
    assert_eq!(
        said(&ran),
        "a no\nno false\nfalse false\nfalse false\nfalse false\n"
    );
    ran.left_outside_alone();
}

/// A locked program changes nothing outside, and not its folder itself.
#[test]
fn a_locked_program_changes_its_folder_alone() {
    let _end = deadline("a_locked_program_changes_its_folder_alone", 120);
    let src = r#"import {
    createDir, removeDir, removeFile, renameFile, writeFile,
} from "std/files"
import { writeAtomic } from "std/files/safe-writes"
import { print } from "std/io"
import { FileError } from "std/files"

fn isOk<T>(r: Result<T, FileError>) -> Bool {
    return match r {
        Ok(_) => true,
        Err(_) => false,
    }
}

fn main() -> Int64 {
    print("\{isOk(writeFile("in/b", "x"))} \{isOk(writeAtomic("in/b", "y"))}")
    print("\{isOk(renameFile("in/b", "in/c"))} \{isOk(removeFile("in/c"))}")
    print("\{isOk(createDir("in/d/e"))} \{isOk(removeDir("in/d/e"))}")
    print("\{isOk(writeFile("out/b.txt", "x"))} \{isOk(removeFile("out/b.txt"))}")
    print("\{isOk(renameFile("in/a.txt", "out/a"))} \{isOk(renameFile("out/b.txt", "in/b"))}")
    print("\{isOk(createDir("out/d"))} \{isOk(removeDir("in/d"))} \{isOk(removeFile("in/a.txt"))}")
    print("\{isOk(removeDir("in"))} \{isOk(renameFile("in", "out/in"))}")
    return 0
}
"#;
    let ran = both("lockedwrites", src, Some("in"), two_files);
    assert_eq!(
        said(&ran),
        "true true\ntrue true\ntrue true\nfalse false\nfalse false\nfalse true true\nfalse false\n"
    );
    ran.left_outside_alone();
}

/// What a locked program starts would not be locked, and a socket is a file too.
#[test]
fn a_locked_program_starts_no_other() {
    let _end = deadline("a_locked_program_starts_no_other", 120);
    let src = r#"import { Command, runCommand } from "std/process"
import { Connection, Listener } from "std/sockets"
import { print } from "std/io"

fn main() -> Int64 {
    if let Err(why) = await runCommand(Command.of("echo", ["hello"])) {
        print(why.reason())
    }
    if let Err(why) = await Listener.openPath("out/s") {
        print("\{why}")
    }
    if let Err(why) = await Connection.openPath("out/s") {
        print("\{why}")
    }
    return 0
}
"#;
    let socket = "the socket's path leaves the folder this program is locked into";
    assert_eq!(
        said(&both("lockedstarts", src, Some("in"), two_files)),
        format!(
            "this program is locked into a folder, and another would not be\n{socket}\n{socket}\n"
        )
    );
}

/// A folder that is not there, and one that is a file, stop the program before it starts.
#[test]
fn a_program_locked_into_nothing_does_not_start() {
    let _end = deadline("a_program_locked_into_nothing_does_not_start", 120);
    let src = r#"import { print } from "std/io"
fn main() -> Int64 {
    print("started")
    return 0
}
"#;
    for lock in ["none", "in/a.txt"] {
        for out in both("lockednowhere", src, Some(lock), two_files).all {
            assert_eq!(out.status.code(), Some(1));
            assert_eq!(norm(&out.stdout), "");
            let why = norm(&out.stderr);
            let start = format!("error: cannot lock the program into {lock}: ");
            assert!(why.starts_with(&start), "{why}");
        }
    }
}

/// The flags of `run` stand before the file, and what stands after it is the program's.
#[test]
fn a_program_takes_a_dir_flag_of_its_own() {
    let dir = scratch("dirflag");
    let src = r#"import { args } from "std/env"
import { print } from "std/io"
fn main() -> Int64 {
    print("\{args()}")
    return 0
}
"#;
    std::fs::write(dir.join("p.vyrn"), src).unwrap();
    let run = |args: &[&str]| {
        let out = vyrn().args(args).current_dir(&*dir).output().unwrap();
        (out.status.code(), norm(&out.stdout))
    };
    let took = (Some(0), "[--dir, x, --set, y]\n".to_string());
    let after = ["p.vyrn", "--dir", "x", "--set", "y"];
    assert_eq!(run(&[&["run"][..], &after].concat()), took);
    assert_eq!(run(&[&["run", "--dir", "."][..], &after].concat()), took);
    assert_eq!(run(&["run", "--dir"]).0, Some(2));
    assert_eq!(
        run(&["build", "--target", "wasm", "--dir", ".", "p.vyrn"]).0,
        Some(2)
    );
}
