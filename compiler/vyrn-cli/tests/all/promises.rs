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
