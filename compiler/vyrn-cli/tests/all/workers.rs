//! `std/parallel` runs jobs on worker instances: each program under `tests/workers/` prints the same
//! bytes, exits the same and frees every block on one worker, two and eight, under `vyrn run`,
//! natively and in the browser shim. The runs on `vyrn run` count the jobs its workers ended, so
//! a silent fall back to the program's own thread fails here.

use super::waits::{on_both_engines, on_every_host};
use crate::common;
use common::*;
use std::path::{Path, PathBuf};
use vyrn_cli::lanes::Which;
use vyrn_cli::wasmrun::{run, Outcome, Run};

fn workers_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/workers")
}

/// The module the program `name` builds to, with the free audit.
fn audited(name: &str) -> Vec<u8> {
    module(name, "1")
}

fn module(name: &str, audit: &str) -> Vec<u8> {
    let dir = scratch("workers");
    let wasm = dir.join("audited.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm", name, "-o"])
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", audit)
        .current_dir(workers_dir())
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{name}: {}", norm(&out.stderr));
    std::fs::read(&wasm).expect("the built module")
}

fn on(bytes: &[u8], name: &str, workers: usize, patient: bool, lanes: Which) -> Outcome {
    let how = Run {
        argv: vec![name.to_string()],
        capture_stdout: true,
        capture_stderr: true,
        workers: Some(workers),
        patient,
        lanes,
        ..Default::default()
    };
    run(bytes, how).expect("the module runs")
}

/// `name` at two and eight workers against one, with the jobs its workers ended in a run that
/// leaves them every job. In the other runs the program may take each job back first.
fn the_same_at_any_count(name: &str) -> (Outcome, usize) {
    let bytes = audited(name);
    let one = on(&bytes, name, 1, false, Which::Worth);
    assert_eq!(one.jobs, 0, "{name}: one worker starts no job");
    let seen = |o: &Outcome| (o.code, norm(&o.stdout), norm(&o.stderr));
    for workers in [2, 8] {
        for _ in 0..5 {
            let many = on(&bytes, name, workers, false, Which::Worth);
            assert_eq!(seen(&many), seen(&one), "{name} at {workers} workers");
        }
    }
    let left = on(&bytes, name, 2, true, Which::None);
    assert_eq!(seen(&left), seen(&one), "{name} by its workers alone");
    (one, left.jobs)
}

/// `name` with every loop that can on two threads and on eight, in the program's memory, against
/// one worker: the run on one, and the fewest loops the threads ran.
fn the_same_in_place(name: &str) -> (Outcome, usize) {
    let bytes = audited(name);
    let one = on(&bytes, name, 1, false, Which::Worth);
    let seen = |o: &Outcome| (o.code, norm(&o.stdout), norm(&o.stderr));
    let mut ran = usize::MAX;
    for workers in [2, 2, 8, 8] {
        let many = on(&bytes, name, workers, false, Which::All);
        assert_eq!(seen(&many), seen(&one), "{name} on {workers} threads");
        ran = ran.min(many.lanes);
    }
    (one, ran)
}

/// Strings, maps, enums, closures and recursive types cross both ways, a job may itself call
/// `std/parallel`, every reducing form equals its sequential loop, and a program that waits and
/// releases what prints calls `std/parallel` with functions that hold neither.
#[test]
fn a_program_prints_the_same_at_any_number_of_workers() {
    for name in [
        "values.vyrn",
        "recursive.vyrn",
        "nested.vyrn",
        "forms.vyrn",
        "again.vyrn",
        "waits.vyrn",
        "map_travels.vyrn",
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

/// A `parallel` loop gives what it gives in order, whatever its turns read and write.
#[test]
fn turns_at_once_give_what_they_give_in_order() {
    // `lane_shapes.vyrn` hands two workers up to eight runs of each loop that has two turns. A
    // run that failed on its worker would run again in the program, and count for less.
    for (name, jobs) in [
        ("lanes.vyrn", None),
        ("lane_reads.vyrn", None),
        ("lane_shapes.vyrn", Some(417)),
        ("lane_totals.vyrn", Some(138)),
        ("lane_nested.vyrn", None),
    ] {
        let (one, ran) = the_same_at_any_count(name);
        assert_eq!((one.code, norm(&one.stderr)), (0, String::new()), "{name}");
        assert!(
            !norm(&one.stdout).contains("differs"),
            "{}",
            norm(&one.stdout)
        );
        assert!(
            jobs.is_none_or(|j| j == ran) && ran > 0,
            "{name}: {ran} jobs"
        );
        let hosts = on_every_host(&workers_dir(), name);
        assert_eq!(
            hosts,
            format!("exit Some(0)\n{}", norm(&one.stdout)),
            "{name}"
        );
    }
}

/// A worker runs a job in the memory where the turns of a loop ran before. An audited build writes a
/// word in every block, so this is a build with no audit.
#[test]
fn a_job_after_a_loop_is_not_taken_for_its_turns() {
    let bytes = module("after_turns.vyrn", "0");
    let one = on(&bytes, "after_turns.vyrn", 1, false, Which::Worth);
    let left = on(&bytes, "after_turns.vyrn", 2, true, Which::None);
    let seen = |o: &Outcome| (o.code, norm(&o.stdout), norm(&o.stderr));
    assert_eq!(seen(&left), seen(&one));
    assert_eq!(one.code, 0, "{}", norm(&one.stderr));
    assert!(left.jobs > 0);
}

/// The trap of a `parallel` loop is the one the loop in order reports.
#[test]
fn turns_at_once_stop_where_the_loop_in_order_does() {
    let (one, _) = the_same_at_any_count("lane_trap.vyrn");
    assert_eq!((one.code, norm(&one.stdout)), (1, "start\n".to_string()));
    let err = norm(&one.stderr);
    assert!(
        err.starts_with("error: no half of 9 (lane_trap.vyrn:"),
        "{err}"
    );
    let hosts = on_every_host(&workers_dir(), "lane_trap.vyrn");
    assert_eq!(hosts, format!("exit Some(1)\nstart\n{err}"));
}

/// Threads that write the program's own memory give what the loop in order gives, and stop at
/// the trap it stops at.
#[test]
fn turns_in_place_give_what_they_give_in_order() {
    for (name, code, loops) in [
        ("lanes.vyrn", 0, 4),
        ("lane_reads.vyrn", 0, 1),
        ("lane_shapes.vyrn", 0, 44),
        ("lane_totals.vyrn", 0, 36),
        ("lane_claims.vyrn", 1, 1),
        ("lane_nested.vyrn", 0, 4),
        ("lane_long.vyrn", 0, 15),
        ("lane_maps.vyrn", 0, 40),
        ("lane_trap.vyrn", 1, 0),
        ("lane_long_trap.vyrn", 1, 0),
    ] {
        let (one, ran) = the_same_in_place(name);
        assert_eq!(one.code, code, "{name}");
        // A worker of `std/parallel` that takes a job runs the job's loops itself.
        assert!(ran >= loops, "{name}: {ran} loops");
        // A native build wakes threads for the long loops alone.
        let hosts = on_every_host(&workers_dir(), name);
        let want = format!(
            "exit Some({code})\n{}{}",
            norm(&one.stdout),
            norm(&one.stderr)
        );
        assert_eq!(hosts, want, "{name}");
    }
}

/// A thread of `beside` and the program give each other values of any kind, a thread starts one of
/// its own, and a program ends with a thread that never does. Nothing is left allocated.
#[test]
fn a_thread_that_stays_answers() {
    let out = on(
        &audited("beside.vyrn"),
        "beside.vyrn",
        2,
        false,
        Which::None,
    );
    assert_eq!((out.code, norm(&out.stderr)), (0, String::new()));
    let want = "a=1 b=12 c=0 \na=2 b=0 c=2 \nfalse none\n35\ntrue late\nend\n";
    assert_eq!(norm(&out.stdout), want);
    let hosts = on_every_host(&workers_dir(), "beside.vyrn");
    assert_eq!(hosts, format!("exit Some(0)\n{want}"));
}

/// What a thread of `beside` stopped with ends the program at its next use of the line, after
/// the values the thread sent before. A page's host starts no thread.
#[test]
fn the_trap_of_a_thread_that_stays_is_the_programs() {
    let out = on(
        &audited("beside_trap.vyrn"),
        "beside_trap.vyrn",
        2,
        false,
        Which::None,
    );
    assert_eq!((out.code, norm(&out.stdout)), (1, "4\n".to_string()));
    let err = norm(&out.stderr);
    let want = "error: a thread of `beside` stopped: no half of 7 (beside_trap.vyrn:";
    assert!(err.starts_with(want), "{err}");
    let hosts = on_both_engines(&workers_dir(), "beside_trap.vyrn");
    assert_eq!(hosts, format!("exit Some(1)\n4\n{err}"));
}
