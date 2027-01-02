//! Each reader of `std` that takes text from outside, against each shape of text: none may end the
//! program, and none may take time by the square of its text. The readers and the shapes stand in
//! `tests/readers.vyrn`; `hostile.rs` has the shapes that one reader alone has reason to fear.

use crate::common::*;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The readers known to be slow. A row whose reader is fast again fails the test, so that whoever
/// mends it takes the row out.
const KNOWN: &[&str] = &["BigInt", "Decimal", "Regex.compile", "tagsOf"];

/// What the reader `name` did wrong, or "".
fn fault(exe: &Path, dir: &Path, name: &str) -> String {
    let place = |kind: &str| dir.join(format!("{}.{kind}", name.replace(' ', "-")));
    let to = |kind: &str| Stdio::from(std::fs::File::create(place(kind)).unwrap());
    let mut child = (Command::new(exe).arg(name))
        .stdout(to("out"))
        .stderr(to("err"))
        .spawn()
        .expect("start it");
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("its end") {
            break Some(status);
        }
        if begun.elapsed() > Duration::from_secs(40) {
            child.kill().expect("stop it");
            child.wait().expect("its end");
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let said = norm(&std::fs::read(place("out")).unwrap());
    let errs = norm(&std::fs::read(place("err")).unwrap());
    let last: Vec<&str> = errs.lines().rev().take(2).collect();
    match status {
        None => format!("{name}: still ran after 40 s, {}\n", last[0]),
        Some(s) if !s.success() => format!("{name}: {}\n", last.join(", ")),
        Some(_) => said,
    }
}

#[test]
fn no_text_stops_or_slows_a_reader() {
    let dir = scratch("readers");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/readers.vyrn");
    let exe = dir.join("readers.exe");
    let built = (Command::new(env!("CARGO_BIN_EXE_vyrn")).arg("build"))
        .args([&source, Path::new("-o"), &exe])
        .output()
        .expect("vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let named = Command::new(&exe).output().expect("the readers");
    let names: Vec<String> = norm(&named.stdout).lines().map(String::from).collect();
    assert!(names.len() > 60, "{names:?}");
    let (left, wrong) = (Mutex::new(names), Mutex::new(BTreeSet::new()));
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().min(4)) {
            scope.spawn(|| loop {
                let Some(name) = left.lock().unwrap().pop() else {
                    break;
                };
                let found = fault(&exe, &dir, &name);
                let known = KNOWN.contains(&name.as_str());
                if known && found.is_empty() {
                    let fast = format!("{name}: fast again, take it out of KNOWN\n");
                    wrong.lock().unwrap().insert(fast);
                } else if !known && !found.is_empty() {
                    wrong.lock().unwrap().insert(found);
                }
            });
        }
    });
    let wrong: String = wrong.into_inner().unwrap().into_iter().collect();
    assert!(wrong.is_empty(), "{wrong}");
}
