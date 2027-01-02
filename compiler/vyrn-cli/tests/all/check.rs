//! Every `tests/check/<name>.vyrn` is a program, and `<name>.stderr` beside it
//! holds what `vyrn check <name>.vyrn` prints, run from `tests/check/`. A
//! program with no `.stderr`, or an empty one, is accepted: exit 0 and nothing
//! printed. One whose `.stderr` holds only warnings is accepted too: exit 0 and
//! exactly those bytes. Any other program is refused: a nonzero exit and
//! exactly the bytes of its `.stderr`.
//!
//! Add a test by adding the two files. `VYRN_PIN=write` writes every `.stderr`
//! from the run and deletes the ones an accepted program leaves empty.
//! `VYRN_ONLY=<substring>` runs the programs whose name contains it.

use crate::common;
use common::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use vyrn_frontend::session::Session;

fn check_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/check")
}

/// Checks one program; returns why it failed, or `None`.
fn verdict(name: &str, write: bool) -> Option<String> {
    let out = vyrn()
        .arg("check")
        .arg(name)
        .current_dir(check_dir())
        .output()
        .expect("run vyrn check");
    let got = norm(&out.stderr);
    let file = check_dir().join(name).with_extension("stderr");
    if write {
        if got.is_empty() {
            let _ = std::fs::remove_file(&file);
        } else {
            std::fs::write(&file, &got).expect("write the .stderr");
        }
    }
    let want = std::fs::read(&file).map(|b| norm(&b)).unwrap_or_default();
    let code = out.status.code();
    let refused = want.lines().any(|l| !l.contains(": warning: "));
    if got == want && out.status.success() != refused {
        return None;
    }
    Some(format!(
        "{name}: exit {code:?}, and the program is {}\n{}",
        if refused { "refused" } else { "accepted" },
        first_diff("stderr", "recorded", &want, "run", &got).unwrap_or_default()
    ))
}

#[test]
fn every_program_prints_its_stderr() {
    let only = std::env::var("VYRN_ONLY").unwrap_or_default();
    let mut names: Vec<String> = std::fs::read_dir(check_dir())
        .expect("read tests/check")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .filter(|n| n.strip_suffix(".vyrn").is_some_and(|s| s.contains(&only)))
        .collect();
    names.sort();
    assert!(
        !names.is_empty(),
        "no program in tests/check matches `{only}`"
    );

    let write = pin_write();
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Some(why) = verdict(name, write) {
                        failures.lock().unwrap().push(why);
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} of {} programs moved; rewrite with VYRN_PIN=write and read the diff\n{}",
        failures.len(),
        names.len(),
        failures.join("\n")
    );
}

/// The Email pattern of a refinement type, with a lookahead and anchors, matches at
/// run time what its tests say.
#[test]
fn an_email_pattern_runs_its_tests() {
    let out = vyrn()
        .arg("test")
        .arg("an_email_pattern_with_a_lookahead_is_checked.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
}

/// A field called by a reserved word is read, written and matched, and JSON has its name.
#[test]
fn a_reserved_word_that_names_a_field_runs_its_tests() {
    let out = vyrn()
        .arg("test")
        .arg("a_reserved_word_names_a_field.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("3 passed, 0 failed"), "{text}");
}

/// `for x in consume xs` owns each element, so a `match` or a `?` in the body takes it apart.
#[test]
fn a_loop_that_takes_its_array_runs_its_tests() {
    let out = vyrn()
        .arg("test")
        .arg("a_loop_that_takes_its_array_owns_each_element.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("4 passed, 0 failed"), "{text}");
}

/// A generator's program is numbered again after its check, and still calls a method in an array
/// literal that stands for a call of a type's own.
#[test]
fn a_generator_calls_a_method_in_an_array_literal() {
    let out = vyrn()
        .arg("test")
        .arg("a_generator_and_a_bench_call_a_method_in_an_array_literal.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
}

/// A `?` hands on a failure of fewer kinds as one of more, a record as one with fewer fields, and
/// both also to a type's own `Fallible`.
#[test]
fn a_question_mark_widens_a_failure_runs_its_tests() {
    let out = vyrn()
        .arg("test")
        .arg("a_question_mark_widens_a_failure.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("4 passed, 0 failed"), "{text}");
}

/// A projection of a type's own `impl` lends a part: a loop walks it, a call borrows it, and a
/// function of its name stays another thing.
#[test]
fn a_projection_of_a_type_runs_its_tests() {
    let out = vyrn()
        .arg("test")
        .arg("an_impl_of_a_type_lends_a_part.vyrn")
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("5 passed, 0 failed"), "{text}");
}

/// A refinement type over a pattern with a backreference is never proved: its
/// tests match on the backtracking search, and a constant that breaks the rule,
/// which the check accepts, traps when it is made.
#[test]
fn a_backreference_refinement_is_checked_at_run_time() {
    let name = "a_refinement_over_a_backreference_is_checked_at_run_time.vyrn";
    let out = vyrn()
        .arg("test")
        .arg(name)
        .current_dir(check_dir())
        .output()
        .expect("run vyrn test");
    let text = norm(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("1 passed, 0 failed"), "{text}");
    let dir = scratch("backref");
    let src = std::fs::read_to_string(check_dir().join(name)).expect("read the program");
    let calls = src.replace("print(d)", "print(d)\n    print(unproved())");
    std::fs::write(dir.join("unproved.vyrn"), calls).expect("write the program");
    let out = vyrn()
        .arg("run")
        .arg("unproved.vyrn")
        .current_dir(&*dir)
        .output();
    let out = out.expect("run vyrn run");
    let said = norm(&out.stdout) + &norm(&out.stderr);
    assert!(said.starts_with("ab-ab\n"), "{said}");
    assert!(said.contains("validation failed for `Doubled`"), "{said}");
    assert_eq!(out.status.code(), Some(1), "{said}");
}

/// Prints what `vyrn check` prints for a program the load refuses, checked in this process.
fn check_here(root: &str) -> String {
    let src = std::fs::read_to_string(root).expect("read the program");
    let std_root = check_dir().join("../../../../std");
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(std_root.to_string_lossy().replace('\\', "/")),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let engine = vyrn_genwasm::engine();
    let mut out = String::new();
    let loaded = {
        let resolver = vyrn_frontend::loader::DiskResolver;
        vyrn_lower::load_warned(&src, root, &opts, &resolver, Some(&*engine)).0
    };
    for d in loaded.err().expect("the program is refused") {
        let file = d.shown_file(root, None);
        out += &format!("{file}:{}:{}: {}\n", d.line, d.col, d.message);
        if let Some(note) = &d.note {
            out += &format!("  note: {note}\n");
        }
    }
    out
}

/// Checking one program leaves nothing behind for the next: two programs checked in one
/// process, then the first again, print what a fresh `vyrn check` prints for each.
#[test]
fn a_check_in_one_process_prints_what_a_fresh_process_prints() {
    vyrn_frontend::movecheck::declare(vyrn_frontend::movecheck::Host::Check);
    let path = |name: &str| {
        let p = check_dir()
            .join(name)
            .canonicalize()
            .expect("the program exists");
        p.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    };
    let first = path("mut_a_field_store.vyrn");
    let second = path("a_generator_annotations_output_is_checked.vyrn");
    let fresh = |root: &str| {
        let out = vyrn()
            .arg("check")
            .arg(root)
            .output()
            .expect("run vyrn check");
        assert!(!out.status.success(), "{root} is refused");
        norm(&out.stderr)
    };
    let runs = [check_here(&first), check_here(&second), check_here(&first)];
    assert_eq!(runs[0], fresh(&first));
    assert_eq!(runs[1], fresh(&second));
    assert_eq!(runs[2], runs[0]);
}

/// A file's absolute path, slash-separated, as `vyrn` keys a root.
fn root_of(path: &Path) -> String {
    let p = path.canonicalize().expect("the program exists");
    p.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
}

/// Building one program leaves nothing behind for the next: two programs
/// compiled in one process, then the first again, write the module a fresh
/// `vyrn build --target wasm` writes for each. The first runs an annotation
/// generator, the second a generator import.
#[test]
fn a_build_in_one_process_writes_what_a_fresh_process_writes() {
    let examples = check_dir().join("../../../../examples");
    let first = root_of(&examples.join("derive.vyrn"));
    let second = root_of(&examples.join("gendemo.vyrn"));
    let engine = vyrn_genwasm::engine();
    let here = |root: &str| -> Vec<u8> {
        let src = std::fs::read_to_string(root).expect("read the program");
        let opts = cli_load(root);
        let resolver = vyrn_frontend::loader::DiskResolver;
        let (program, world) =
            vyrn_lower::load_warned(&src, root, &opts, &resolver, Some(&*engine))
                .0
                .expect("the program loads");
        vyrn_codegen::direct::compile(&program, world, &vyrn_codegen::direct::no_translator)
            .expect("the program compiles")
    };
    let dir = scratch("one-process-build");
    let fresh = |root: &str| -> Vec<u8> {
        let out = dir.join("out.wasm");
        let run = vyrn()
            .args(["build", root, "--target", "wasm", "-o"])
            .arg(&out)
            .output()
            .expect("run vyrn build");
        assert!(run.status.success(), "{}", norm(&run.stderr));
        std::fs::read(&out).expect("read the module")
    };
    let runs = [here(&first), here(&second), here(&first)];
    assert!(runs[0] == fresh(&first), "derive.vyrn built after nothing");
    assert!(
        runs[1] == fresh(&second),
        "gendemo.vyrn built after derive.vyrn"
    );
    assert!(runs[2] == runs[0], "derive.vyrn built after gendemo.vyrn");
}

/// The editor's analysis leaves nothing behind in its session: two programs
/// analysed in one session, then the first again, give the diagnostics a fresh
/// session gives for each.
#[test]
fn an_editor_analysis_on_one_thread_gives_what_a_fresh_thread_gives() {
    let first = root_of(&check_dir().join("mut_a_field_store.vyrn"));
    let second = root_of(&check_dir().join("a_generator_annotations_output_is_checked.vyrn"));
    let analyze = |root: &str, session: &std::sync::Arc<Session>| -> String {
        let src = std::fs::read_to_string(root).expect("read the program");
        let opts = cli_load(root);
        let opts = vyrn_frontend::loader::LoadOptions {
            expansions: Default::default(),
            session: Some(session.clone()),
            ..opts
        };
        let engine = vyrn_genwasm::engine();
        let resolver = vyrn_frontend::loader::DiskResolver;
        let a = vyrn_frontend::analyze_judged(
            &src,
            Some((root, &opts, &resolver)),
            Some(&*engine),
            &vyrn_lower::JUDGE,
        );
        assert!(!a.diagnostics.is_empty(), "{root} is refused");
        format!("{:?}", a.diagnostics)
    };
    let on_thread = |roots: Vec<String>| -> Vec<String> {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || {
                let session = Session::new(true);
                roots.iter().map(|r| analyze(r, &session)).collect()
            })
            .expect("spawn a thread")
            .join()
            .expect("the analyses finish")
    };
    let runs = on_thread(vec![first.clone(), second.clone(), first.clone()]);
    assert_eq!(runs[0], on_thread(vec![first])[0]);
    assert_eq!(runs[1], on_thread(vec![second])[0]);
    assert_eq!(runs[2], runs[0]);
}
