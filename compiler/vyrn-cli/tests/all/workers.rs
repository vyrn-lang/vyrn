//! `std/par` runs jobs on worker instances: each program under `tests/workers/` prints the same
//! bytes, exits the same and frees every block on one worker, two and eight, under `vyrn run`,
//! natively and in the browser shim. The runs on `vyrn run` count the jobs its workers ended, so
//! a silent fall back to the program's own thread fails here.

use super::waits::on_every_host;
use crate::common;
use common::*;
use std::path::{Path, PathBuf};
use vyrn_cli::wasmrun::{run, Outcome, Run};

fn workers_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/workers")
}

/// The module the program `name` builds to, with the free audit.
fn audited(name: &str) -> Vec<u8> {
    let dir = scratch("workers");
    let wasm = dir.join("audited.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm", name, "-o"])
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(workers_dir())
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{name}: {}", norm(&out.stderr));
    std::fs::read(&wasm).expect("the built module")
}

fn on(bytes: &[u8], name: &str, workers: usize, patient: bool) -> Outcome {
    let how = Run {
        argv: vec![name.to_string()],
        capture_stdout: true,
        capture_stderr: true,
        workers: Some(workers),
        patient,
        ..Default::default()
    };
    run(bytes, how).expect("the module runs")
}

/// `name` at two and eight workers against one, with the jobs its workers ended in a run that
/// leaves them every job. In the other runs the program may take each job back first.
fn the_same_at_any_count(name: &str) -> (Outcome, usize) {
    let bytes = audited(name);
    let one = on(&bytes, name, 1, false);
    assert_eq!(one.jobs, 0, "{name}: one worker starts no job");
    let seen = |o: &Outcome| (o.code, norm(&o.stdout), norm(&o.stderr));
    for workers in [2, 8] {
        for _ in 0..5 {
            let many = on(&bytes, name, workers, false);
            assert_eq!(seen(&many), seen(&one), "{name} at {workers} workers");
        }
    }
    let left = on(&bytes, name, 2, true);
    assert_eq!(seen(&left), seen(&one), "{name} by its workers alone");
    (one, left.jobs)
}

/// Strings, maps, enums, closures and recursive types cross both ways, a job may itself call
/// `std/par`, every reducing form equals its sequential loop, and a program that waits and
/// releases what prints calls `std/par` with functions that hold neither.
#[test]
fn a_program_prints_the_same_at_any_number_of_workers() {
    for name in [
        "values.vyrn",
        "recursive.vyrn",
        "nested.vyrn",
        "forms.vyrn",
        "again.vyrn",
        "waits.vyrn",
    ] {
        let (one, jobs) = the_same_at_any_count(name);
        assert_eq!((one.code, norm(&one.stderr)), (0, String::new()), "{name}");
        assert!(jobs > 0, "{name}: no worker ran a job");
        let hosts = on_every_host(&workers_dir(), name);
        assert_eq!(
            hosts,
            format!("exit Some(0)\n{}", norm(&one.stdout)),
            "{name}"
        );
    }
}

/// The trap reported is the first in the order of the elements, whichever worker trapped first.
#[test]
fn the_first_trap_in_order_is_the_programs() {
    let (one, _) = the_same_at_any_count("trap.vyrn");
    assert_eq!((one.code, norm(&one.stdout)), (1, "before\n".to_string()));
    let err = norm(&one.stderr);
    assert!(err.starts_with("error: no half of 7 (trap.vyrn:"), "{err}");
    let hosts = on_every_host(&workers_dir(), "trap.vyrn");
    assert_eq!(hosts, format!("exit Some(1)\nbefore\n{err}"));
}
