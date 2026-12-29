//! Runs each `$ vyrn ..` line of a code block under `site/content/` at the
//! repository root and holds the block to what the command prints. A line that
//! is `...` stands for any number of lines, and one that begins `1> ` is typed into the
//! command at its prompt.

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

/// What a reader types on `line`, after a prompt such as `12> `.
fn typed(line: &str) -> Option<&str> {
    let (n, text) = line.split_once("> ")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(text)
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
        for (cmd, mut want) in shown(&text) {
            ran += 1;
            let dir = scratch("pagesays");
            let input = dir.join("typed");
            let typed: Vec<&str> = want.iter().filter_map(|l| typed(l)).collect();
            std::fs::write(&input, typed.join("\n")).expect("the input is written");
            want.retain(|l| self::typed(l).is_none());
            let mut run = vyrn();
            run.args(cmd.split(' '));
            let ran = run_io(run, &root, &input);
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
fn an_elision_stands_for_any_lines() {
    assert!(reads(&["...", "b", "..."], &["a", "b"]));
    assert!(reads(&["a", "...", "c"], &["a", "b", "b", "c"]));
    assert!(!reads(&["a", "..."], &["b"]));
    assert!(!reads(&["a"], &["a", "b"]));
}
