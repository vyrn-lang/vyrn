//! Runs each `$ vyrn ..` line of a code block under `site/content/` at the
//! repository root and holds the block to what the command prints. A line that
//! is `...` stands for any number of lines.
//!
//! A program of `site/guide/` with a `.stdout` beside it is held to that file, which
//! the page shows as its output. `VYRN_PIN=write` records the files again.

use crate::common;
use common::*;
use std::path::{Path, PathBuf};

fn pages_in(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("a content directory reads") {
        let p = e.expect("an entry reads").path();
        if p.is_dir() {
            pages_in(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

/// Each command of `page`'s code blocks, with the lines the page prints
/// under it.
fn shown(page: &str) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    let (mut inside, mut under) = (false, false);
    for line in page.lines() {
        if line.starts_with("```") {
            (inside, under) = (!inside, false);
        } else if let Some(cmd) = line.strip_prefix("$ vyrn ").filter(|_| inside) {
            out.push((cmd, Vec::new()));
            under = true;
        } else if under {
            out.last_mut().expect("a command stands above").1.push(line);
        }
    }
    out
}

/// Whether `want` reads as `got`, where a `...` of `want` skips any lines.
fn reads(want: &[&str], got: &[&str]) -> bool {
    match want {
        [] => got.is_empty(),
        ["...", rest @ ..] => (0..=got.len()).any(|n| reads(rest, &got[n..])),
        [w, rest @ ..] => got
            .split_first()
            .is_some_and(|(g, more)| w == g && reads(rest, more)),
    }
}

#[test]
fn a_page_prints_what_its_command_prints() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut pages = Vec::new();
    pages_in(&root.join("site/content"), &mut pages);
    pages.sort();
    let (mut ran, mut wrong) = (0, String::new());
    for page in &pages {
        let text = norm(&std::fs::read(page).expect("the page reads"));
        for (cmd, want) in shown(&text) {
            ran += 1;
            let ran = vyrn().current_dir(&root).args(cmd.split(' ')).output();
            let ran = ran.expect("vyrn runs");
            let got = norm(&ran.stdout) + &norm(&ran.stderr);
            // A page shows no blank line at the end of a block.
            if !reads(&want, &got.trim_end().lines().collect::<Vec<_>>()) {
                let page = page.strip_prefix(&root).unwrap_or(page).display();
                wrong += &format!("{page}: `vyrn {cmd}` prints\n{got}\n");
            }
        }
    }
    assert!(ran > 0, "no page shows a command");
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_guide_program_prints_its_recorded_output() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let write = std::env::var("VYRN_PIN").is_ok_and(|v| v == "write");
    let (mut ran, mut wrong) = (0, String::new());
    for e in std::fs::read_dir(root.join("site/guide")).expect("the guide reads") {
        let recorded = e.expect("an entry reads").path();
        if recorded.extension().is_none_or(|x| x != "stdout") {
            continue;
        }
        ran += 1;
        let program = recorded.with_extension("vyrn");
        let run = vyrn().arg("run").arg(&program).output();
        let run = run.expect("vyrn runs");
        let got = norm(&run.stdout);
        if write && run.status.success() {
            std::fs::write(&recorded, got).expect("the output is recorded");
        } else if norm(&std::fs::read(&recorded).expect("the output reads")) != got
            || !run.status.success()
        {
            wrong += &format!(
                "{}: prints\n{got}{}\n",
                program.display(),
                norm(&run.stderr)
            );
        }
    }
    assert!(ran > 0, "no program has a recorded output");
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn an_elision_stands_for_any_lines() {
    assert!(reads(&["...", "b", "..."], &["a", "b"]));
    assert!(reads(&["a", "...", "c"], &["a", "b", "b", "c"]));
    assert!(!reads(&["a", "..."], &["b"]));
    assert!(!reads(&["a"], &["a", "b"]));
}
