//! The guard mutation gate: each refusal guard written `guard!(..)` is
//! disabled in turn, and some corpus root must then print another verdict
//! or another refusal. A guard no root makes hold is `unreached`; a guard
//! whose disabling moves no root's output is `redundant`. Both are held to
//! `tests/pins/guardmut-known.tsv`, which only shrinks ([`known_ratchet`]).
//!
//! `vyrn` must be built with `--features guardmut` (`vyrn_frontend::guard`).
//! A first run of every root logs the guards that hold; a guard then runs
//! only the roots that made it hold, under `VYRN_GUARD_MUTE`, since a
//! disabled condition changes nothing where it was false.

#![cfg(feature = "guardmut")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

mod common;
use common::*;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The name of every guard under `vyrn-frontend/src` and `vyrn-lower/src`,
/// in file order: the first argument of each `guard!(name, cond)`.
fn guards() -> Vec<String> {
    let compiler = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for dir in ["vyrn-frontend/src", "vyrn-lower/src"] {
        rust_files(&compiler.join(dir), &mut files);
    }
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).expect("a source file reads");
        for (at, _) in text.match_indices("guard!(") {
            let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
            if text[start..at].trim_start().starts_with("//") {
                continue;
            }
            let args = &text[at + "guard!(".len()..];
            let name = args.split(',').next().expect("a guard names its row");
            out.push(name.trim().to_string());
        }
    }
    out
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("a source directory reads") {
        let p = e.expect("an entry reads").path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// What `vyrn check root` exits with and prints, from the repo root, with
/// `env` set.
fn check(root: &str, env: &[(&str, &Path)]) -> String {
    let mut cmd = vyrn();
    cmd.current_dir(repo_root()).args(["check", root]);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let o = cmd.output().expect("vyrn runs");
    format!(
        "{:?}\n{}\n{}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// `f` over `items` on every core, in order.
fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out: Mutex<BTreeMap<usize, R>> = Mutex::new(BTreeMap::new());
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                let r = f(i, item);
                out.lock().unwrap().insert(i, r);
            });
        }
    });
    out.into_inner().unwrap().into_values().collect()
}

#[test]
#[ignore = "checks every corpus root, then again per guard with the guard disabled; run explicitly: cargo test --release -p vyrn-cli --features guardmut --test guardmut -- --ignored --nocapture"]
fn every_refusal_guard_decides_some_roots_verdict() {
    let _deadline = deadline("guardmut", 1200);
    let started = std::time::Instant::now();
    let guards = guards();
    let names: BTreeSet<&String> = guards.iter().collect();
    assert_eq!(names.len(), guards.len(), "two guards share a name");

    let mut roots = Vec::new();
    for dir in ["examples", "std", "site", "compiler/vyrn-cli/tests"] {
        roots_in(&repo_root().join(dir), &mut roots);
    }
    roots.sort();
    let roots: Vec<String> = (roots.iter())
        .map(|p| {
            let rel = p.strip_prefix(repo_root()).unwrap();
            rel.to_string_lossy().replace('\\', "/")
        })
        .collect();

    let logs = scratch("guardmut");
    let base: Vec<(String, Vec<String>)> = par_map(&roots, |i, root| {
        let log = logs.join(format!("{i}.log"));
        let said = check(root, &[("VYRN_GUARD_LOG", &log)]);
        let held = std::fs::read_to_string(&log).unwrap_or_default();
        (said, held.lines().map(str::to_string).collect())
    });

    let verdicts: Vec<Option<&str>> = par_map(&guards, |_, g| {
        let mut firing = (base.iter().enumerate()).filter(|(_, (_, held))| held.contains(g));
        let Some(first) = firing.next() else {
            return Some("unreached");
        };
        let mute = Path::new(g.as_str());
        let moved = std::iter::once(first)
            .chain(firing)
            .any(|(i, (said, _))| check(&roots[i], &[("VYRN_GUARD_MUTE", mute)]) != *said);
        (!moved).then_some("redundant")
    });

    let survivors: BTreeMap<String, String> = (guards.iter().zip(&verdicts))
        .filter_map(|(g, v)| v.map(|v| (g.clone(), v.to_string())))
        .collect();
    eprintln!(
        "guardmut: {} roots, {} guards, {} decide a verdict, {} survive, {:.0?}",
        roots.len(),
        guards.len(),
        guards.len() - survivors.len(),
        survivors.len(),
        started.elapsed()
    );
    for (name, kind) in &survivors {
        eprintln!("  {kind}\t{name}");
    }
    let fresh = known_ratchet("guardmut-known.tsv", &survivors);
    assert!(
        fresh.is_empty(),
        "{} guard(s) survive and the known list does not name them:\n{}",
        fresh.len(),
        (fresh.iter())
            .map(|(id, k)| format!("  {id}\t{k}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
