//! Fuzzes Vyrn itself, for `VYRN_FUZZ` seconds a test (20 without it).
//!
//! `VYRN_FUZZ_SEED` chooses the programs; the same seed gives the same ones, in the same order
//! on each thread. Each failing program is written under `$VYRN_FUZZ_OUT` (default: the temp
//! directory's `vyrn-fuzz`).

#[path = "../common/mod.rs"]
mod common;
mod programs;
use common::*;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A source of numbers (SplitMix64).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn of<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

fn number(name: &str, or: u64) -> u64 {
    std::env::var(name).map_or(or, |v| v.parse().expect("the variable is a number"))
}

fn out() -> PathBuf {
    let dir = std::env::var_os("VYRN_FUZZ_OUT").map(PathBuf::from);
    let dir = dir.unwrap_or_else(|| std::env::temp_dir().join("vyrn-fuzz"));
    std::fs::create_dir_all(&dir).expect("the directory of failures is made");
    dir
}

/// Where the last panic was. The compiler's own threads panic too.
static PLACE: Mutex<String> = Mutex::new(String::new());

/// Runs `one(random, file)` on every core until the time is over. It writes the program it
/// makes to `file`. This panics with the first line of each failure, each once.
fn fuzz(what: &str, one: impl Fn(&mut Random, &Path) -> Result<(), String> + Sync) {
    let until = Instant::now() + Duration::from_secs(number("VYRN_FUZZ", 20));
    let seed = number("VYRN_FUZZ_SEED", 1);
    let failures = Mutex::new(std::collections::BTreeMap::<String, PathBuf>::new());
    let total = std::sync::atomic::AtomicUsize::new(0);
    let dir = out();
    let (one, failures_of, total_of) = (&one, &failures, &total);
    // A panic is told by its place, which two faults do not share.
    std::panic::set_hook(Box::new(|panic| {
        let at = panic.location().map_or(String::new(), |l| l.to_string());
        *PLACE.lock().expect("a place is a text") = at;
    }));
    std::thread::scope(|s| {
        for thread in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            // A program that ends the whole process is still here.
            let file = dir.join(format!("{what}-{thread}.vyrn"));
            let mut random = Random(seed.wrapping_mul(1000) + thread as u64);
            let dir = &dir;
            std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES)
                .spawn_scoped(s, move || {
                    while Instant::now() < until {
                        total_of.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let ran = catch_unwind(AssertUnwindSafe(|| one(&mut random, &file)));
                        let why = match ran {
                            Ok(Ok(())) => continue,
                            Ok(Err(why)) => why,
                            Err(e) => format!(
                                "panicked at {}: {}",
                                PLACE.lock().expect("a place is a text"),
                                said(&e)
                            ),
                        };
                        let mut all = failures_of.lock().expect("no thread panics here");
                        let first = why.lines().next().unwrap_or_default().to_string();
                        let kept = dir.join(format!("{what}-failure-{}.vyrn", all.len()));
                        all.entry(first).or_insert_with_key(|first| {
                            println!("{}: {first}", kept.display());
                            std::fs::copy(&file, &kept).expect("the failing program is kept");
                            kept
                        });
                    }
                    let _ = std::fs::remove_file(&file);
                })
                .expect("the thread starts");
        }
    });
    drop(std::panic::take_hook());
    let failures = failures.into_inner().expect("no thread panics here");
    println!("{what}: {} programs", total.into_inner());
    let list: String = (failures.iter())
        .map(|(why, at)| format!("\n{}: {why}", at.display()))
        .collect();
    assert!(failures.is_empty(), "{} failures:{list}", failures.len());
}

/// The words of a panic.
fn said(e: &Box<dyn std::any::Any + Send>) -> String {
    let text = e.downcast_ref::<String>().cloned();
    text.or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// The words, numbers, texts, runs of spaces and signs of `src`.
fn pieces(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        let kind = |c: char| match c {
            _ if c.is_alphanumeric() || c == '_' => 1,
            _ if c.is_whitespace() => 2,
            _ => 0,
        };
        let len = match c {
            '"' => (rest[1..].find('"')).map_or(1, |n| n + 2),
            _ if kind(c) == 0 => c.len_utf8(),
            _ => rest.find(|d| kind(d) != kind(c)).unwrap_or(rest.len()),
        };
        out.push(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

/// `src` with a few of its pieces removed, repeated, moved or taken from `other`.
fn broken(src: &str, other: &str, random: &mut Random) -> String {
    let mut all = pieces(src);
    let others = pieces(other);
    for _ in 0..1 + random.below(3) {
        if all.is_empty() {
            break;
        }
        let at = random.below(all.len());
        let to = (at + 1 + random.below(12)).min(all.len());
        match random.below(8) {
            0 => drop(all.remove(at)),
            1 => drop(all.drain(at..to)),
            2 => all.insert(at, all[at]),
            3 => {
                let again = all[at..to].to_vec();
                all.splice(to..to, again);
            }
            4 => {
                let b = random.below(all.len());
                all.swap(at, b);
            }
            5 => all.truncate(at.max(1)),
            6 if !others.is_empty() => {
                let from = random.below(others.len());
                let end = (from + 1 + random.below(20)).min(others.len());
                all.splice(at..to, others[from..end].iter().copied());
            }
            _ => all[at] = random.of(&NEARBY),
        }
    }
    all.concat()
}

/// What code is often one piece away from.
const NEARBY: [&str; 32] = [
    "9223372036854775808",
    "-9223372036854775808",
    "18446744073709551616",
    "1.0e999",
    "5.0e-324",
    "\u{feff}",
    "\u{10ffff}",
    "\r",
    "9223372036854775807",
    "-",
    "0",
    "{",
    "}",
    "(",
    ")",
    "[",
    "]",
    "<",
    ">",
    "|",
    "where",
    "modify",
    "consume",
    "\"",
    "\\{",
    "é",
    "\0",
    "match",
    "=>",
    "..",
    "self",
    "fn",
];

/// How long one program may take to check.
const SLOW: Duration = Duration::from_secs(20);

#[test]
#[ignore = "fuzzes for VYRN_FUZZ seconds; run explicitly: cargo test --release -p vyrn-cli --test fuzzing -- --ignored"]
fn a_broken_program_is_refused_and_never_ends_the_compiler() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut roots = Vec::new();
    for dir in ["check", "refusals", "../../../examples"] {
        roots_in(&tests.join(dir), &mut roots);
    }
    roots.sort();
    let corpus: Vec<(PathBuf, String)> = (roots.into_iter())
        .filter_map(|p| Some((p.clone(), std::fs::read_to_string(p).ok()?)))
        .filter(|(_, src)| src.len() < 6000)
        .collect();
    fuzz("broken", |random, file| {
        let (root, src) = random.of(&corpus);
        let other = &random.of(&corpus).1;
        let src = format!(
            "// In place of {}\n{}",
            root.display(),
            broken(src, other, random)
        );
        std::fs::write(file, &src).expect("the program is written");
        let from = Instant::now();
        let root = root.to_string_lossy().replace('\\', "/");
        let opts = cli_load(&root);
        let found = vyrn_frontend::analyze_judged(
            &src,
            Some((&root, &opts, &vyrn_frontend::loader::DiskResolver)),
            Some(&*vyrn_genwasm::engine()),
            &vyrn_lower::JUDGE,
        );
        if from.elapsed() > SLOW {
            return Err(format!("{root} takes {:?} to check", from.elapsed()));
        }
        formatted(&src)?;
        drop(found);
        Ok(())
    });
}

/// Whether `vyrn fmt` of `src` is stable, and parses where `src` does.
fn formatted(src: &str) -> Result<(), String> {
    let style = vyrn_frontend::fmt::Style::default();
    let Ok(once) = vyrn_frontend::fmt::fmt(src, &style) else {
        return Ok(());
    };
    let parses = |s: &str| {
        let tokens = vyrn_frontend::lexer::lex(s);
        tokens.is_ok_and(|t| vyrn_frontend::parser::parse_accum(t).1.is_empty())
    };
    if !parses(src) {
        return Ok(());
    }
    if !parses(&once) {
        return Err("the formatted program does not parse".to_string());
    }
    match vyrn_frontend::fmt::fmt(&once, &style) {
        Ok(twice) if twice == once => Ok(()),
        _ => Err("the formatter changes what it formatted".to_string()),
    }
}

/// What a run printed and how it ended.
#[derive(PartialEq)]
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

/// Runs `cmd`, for [`LONGEST`] at most. Its streams go through the files beside `file`.
fn ran(cmd: &mut std::process::Command, file: &Path) -> Ran {
    let (out, err) = (file.with_extension("out"), file.with_extension("err"));
    let made = |at: &Path| std::fs::File::create(at).expect("the output file is made");
    let mut child = (cmd.stdin(std::process::Stdio::null()))
        .stdout(made(&out))
        .stderr(made(&err))
        .spawn()
        .expect("the program starts");
    let until = Instant::now() + LONGEST;
    let code = loop {
        match child.try_wait().expect("the program is waited for") {
            Some(status) => break status.code(),
            None if Instant::now() > until => {
                child
                    .kill()
                    .and_then(|()| child.wait())
                    .expect("the program is stopped");
                break Some(ENDLESS);
            }
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    };
    let text = |at: &Path| norm(&std::fs::read(at).expect("the output reads"));
    Ran {
        code,
        out: if code == Some(ENDLESS) {
            String::new()
        } else {
            text(&out)
        },
        err: text(&err),
    }
}

/// How long a run may take, its build included: proofs of a long function take seconds.
const LONGEST: Duration = Duration::from_secs(40);

/// How a run ends that was stopped.
const ENDLESS: i32 = -999;

/// The run that removes no check, and looks for values that no one released.
const KEPT: &str = "every check kept";

/// The release build that looks for them too.
const AUDITED: &str = "the release build that looks for leaks";

/// Runs the program at `file` on the wasm engine, which counts the checks it removed, with
/// every check, and as the machine code of each kind of build. `Ok(false)`: `vyrn check` refuses it.
fn agrees(file: &Path) -> Result<bool, String> {
    let checked = ran(vyrn().arg("check").arg(file), file);
    let ours = ["panicked", "internal error"]
        .iter()
        .any(|w| checked.err.contains(w));
    if checked.code == Some(1) && !ours {
        return Ok(false);
    }
    let log = file.with_extension("log");
    let exe = file.with_extension("exe");
    let _ = (std::fs::remove_file(&log), std::fs::remove_file(&exe));
    if checked.code != Some(0) {
        return Err(format!(
            "the check ends with {:?}: {}\n{}",
            checked.code,
            told(&checked),
            checked.err
        ));
    }
    let engine = ran(vyrn().env("VYRN_CHECKS", &log).arg("run").arg(file), file);
    // A program that does not end in time says nothing, and would take the time of hundreds.
    if engine.code == Some(ENDLESS) {
        return Ok(true);
    }
    let mut kept = vyrn();
    kept.env("VYRN_CHECKS", "keep").env("VYRN_LEAK_CHECK", "1");
    let kept = ran(kept.arg("run").arg(file), file);
    let mut runs = vec![("the engine", engine), (KEPT, kept)];
    for (what, how, audit) in [
        ("the quick build", &["build", "--quick"][..], "0"),
        ("the release build", &["build"], "0"),
        (AUDITED, &["build"], "1"),
    ] {
        let mut build = vyrn();
        build.env("VYRN_LEAK_CHECK", audit).args(how);
        let built = ran(build.arg(file).arg("-o").arg(&exe), file);
        // Each engine may end with the same internal error, and their agreement would hide
        // it: a program that the check accepts is one that builds.
        if built.code != Some(0) {
            let whole = std::fs::read_to_string(file).is_ok_and(|s| s.contains("fn main("));
            return match whole {
                true => Err(format!("{what} fails: {}\n{}", told(&built), built.err)),
                false => Ok(false),
            };
        }
        runs.push((what, ran(&mut std::process::Command::new(&exe), file)));
    }
    // The allocator that looks for leaks takes long where much is live.
    runs.retain(|(what, run)| ![KEPT, AUDITED].contains(what) || run.code != Some(ENDLESS));
    let (first, rest) = runs.split_first().expect("five runs");
    for (what, run) in rest {
        if *run != first.1 {
            return Err(format!(
                "{} and {what} differ: {}\n{:?} and {:?}\n{}\n{}",
                first.0,
                kind(&first.1, run),
                first.1.code,
                run.code,
                first.1.err,
                run.err
            ));
        }
    }
    if first.1.out.contains(programs::WRONG) {
        return Err(programs::WRONG.to_string());
    }
    match first.1.code {
        Some(0 | 1) => Ok(true),
        code => Err(format!(
            "the run ends with {code:?}: {}",
            kind(&first.1, &first.1)
        )),
    }
}

/// What differs, in words without numbers, so that one fault is one failure.
fn kind(a: &Ran, b: &Ran) -> String {
    match (a.code == b.code, a.err == b.err) {
        (true, true) => "what they print".to_string(),
        _ => format!("`{}` and `{}`", told(a), told(b)),
    }
}

/// The first line of its error, without numbers.
fn told(r: &Ran) -> String {
    let line = r.err.lines().find(|l| !l.trim().is_empty());
    (line.unwrap_or("no error").chars())
        .filter(|c| !c.is_ascii_digit())
        .take(120)
        .collect()
}

/// How long one failing program is made smaller.
const SMALLER: Duration = Duration::from_secs(90);

/// `src` without each line or block it fails without, as far as [`SMALLER`] goes.
fn smaller(src: &str, file: &Path, fails: impl Fn() -> bool) -> String {
    let mut lines: Vec<String> = src.lines().map(str::to_string).collect();
    let mut at = lines.len();
    let until = Instant::now() + SMALLER;
    while at > 0 && Instant::now() < until {
        at -= 1;
        if lines[at].ends_with(programs::STEP) {
            continue;
        }
        // A block goes whole, then its first and last line, then a line.
        let depth = |l: &String| l.len() - l.trim_start().len();
        let end =
            (lines[at + 1..].iter()).position(|l| depth(l) <= depth(&lines[at]) && !l.is_empty());
        let end = end.map_or(at, |n| at + 1 + n);
        let without = |gone: &dyn Fn(usize) -> bool| -> Vec<String> {
            (lines.iter().enumerate())
                .filter(|(i, _)| !gone(*i))
                .map(|(_, l)| l.clone())
                .collect()
        };
        let tries = [
            without(&|i| lines[at].ends_with('{') && (at..=end).contains(&i)),
            without(&|i| lines[at].ends_with('{') && (i == at || i == end)),
            without(&|i| i == at),
        ];
        for t in tries {
            std::fs::write(file, t.join("\n") + "\n").expect("the program is written");
            if t.len() < lines.len() && fails() {
                lines = t;
                break;
            }
        }
    }
    lines.join("\n") + "\n"
}

#[test]
#[ignore = "fuzzes for VYRN_FUZZ seconds; run explicitly: cargo test --release -p vyrn-cli --test fuzzing -- --ignored"]
fn a_program_runs_the_same_everywhere() {
    let refused = std::sync::atomic::AtomicUsize::new(0);
    let known = Mutex::new(std::collections::BTreeSet::new());
    fuzz("program", |random, file| {
        let src = programs::program(random);
        std::fs::write(file, &src).expect("the program is written");
        let why = match agrees(file) {
            Ok(true) => return Ok(()),
            Ok(false) => {
                refused.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Ok(());
            }
            Err(why) => why,
        };
        let first = |why: &str| why.lines().next().unwrap_or_default().to_string();
        if known.lock().expect("a set of texts").insert(first(&why)) {
            let fails = || agrees(file).is_err_and(|w| first(&w) == first(&why));
            let small = smaller(&src, file, fails);
            std::fs::write(file, small).expect("the program is written");
        }
        Err(why)
    });
    println!("{} of them refused", refused.into_inner());
}
