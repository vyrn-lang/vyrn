//! `--profile`, `--profile=time` and `vyrn profile`, which reads the last run they saved.

use crate::common::{norm, scratch, vyrn, Scratch};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const PROGRAM: &str = "import { print, readLine } from \"std/io\"

fn fib(n: Int64) -> Int64 {
    if n < 2 { return n }
    return fib(n - 1) + fib(n - 2)
}

fn words(n: Int64) -> Int64 {
    let mut total = 0
    let mut i = 0
    while i < n {
        let s = \"word \\{i}\"
        total = total + s.byteLength
        i = i + 1
    }
    return total
}

fn idle() -> Int64 {
    return match readLine() {
        Some(line) => line.byteLength,
        None => 0,
    }
}

fn main() -> Int64 {
    print(\"\\{fib(15)}\")
    print(\"\\{words(100)}\")
    print(\"\\{idle()}\")
    return 0
}

test \"fib\" { assert(fib(15) == 610) }
test \"wrong\" { assert(fib(5) == 6) }
";

fn program(tag: &str, source: &str) -> (Scratch, PathBuf) {
    let dir = scratch(tag);
    let file = dir.join("app.vyrn");
    std::fs::write(&file, source).unwrap();
    (dir, file)
}

fn ran(cmd: &mut Command) -> Output {
    cmd.stdin(Stdio::null()).output().expect("vyrn starts")
}

fn ask(file: &std::path::Path, args: &[&str]) -> Output {
    ran(vyrn().arg("profile").arg(file).args(args))
}

fn answer(file: &std::path::Path, args: &[&str]) -> String {
    let out = ask(file, args);
    assert!(out.status.success(), "{args:?}: {}", norm(&out.stderr));
    norm(&out.stdout)
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no `{part}` in:\n{text}");
    }
}

/// The number that starts the row ending in `name`, in the table of functions.
fn first(text: &str, name: &str) -> u64 {
    let row = text.lines().find(|l| l.ends_with(&format!("  {name}")));
    let row = row.unwrap_or_else(|| panic!("no row of {name}:\n{text}"));
    let number = row.split_whitespace().next().unwrap().replace(',', "");
    number.parse().unwrap()
}

/// A default runs in the function it belongs to, so a call that leaves an argument out is one
/// call of that function, a recursive one included.
#[test]
fn a_default_is_measured_in_its_function() {
    let source = "\
fn down(n: Int64, seen: Array<Int64> = [n]) -> Int64 {
    if n == 0 {
        return seen.length
    }
    return down(n - 1)
}

fn main() -> Int64 {
    return down(3) - 1
}
";
    let (_dir, file) = program("profile-default", source);
    let run = ran(vyrn().args(["run", "--profile"]).arg(&file));
    assert!(run.status.success(), "{}", norm(&run.stderr));
    let calls = answer(&file, &["--by", "calls"]);
    assert_eq!(first(&calls, "down"), 4, "{calls}");
    has(&calls, &[":1  down  allocates `Array<Int64>`"]);
    assert!(!calls.contains('@'), "{calls}");
}

/// `fib(15)` makes 1,973 calls. A call `fib` makes of itself folds into its first record, and
/// every one is counted.
#[test]
fn a_saved_run_answers_without_running_again() {
    let (_dir, file) = program("profile-ask", PROGRAM);
    let none = ask(&file, &[]);
    assert_eq!(none.status.code(), Some(2));
    has(&norm(&none.stderr), &["no saved run", "--profile"]);

    let run = ran(vyrn().args(["run", "--profile"]).arg(&file));
    assert!(run.status.success(), "{}", norm(&run.stderr));
    assert_eq!(norm(&run.stdout), "610\n690\n0\n");
    let whole = answer(&file, &[]);
    assert!(
        norm(&run.stderr).starts_with(&whole),
        "the saved run reads as it was printed:\n{whole}"
    );
    let calls = answer(&file, &["--by", "calls", "--rows", "1"]);
    assert_eq!(first(&calls, "fib"), 1973, "{calls}");
    has(&calls, &["more functions"]);

    let words = answer(&file, &["--function", "words"]);
    has(
        &words,
        &[":8\n", "callers", "main", "callees", ":12  words  "],
    );
    let near = ask(&file, &["--function", "wor"]);
    assert_eq!(near.status.code(), Some(2));
    has(&norm(&near.stderr), &["these did:", "words"]);
    has(
        &norm(&ask(&file, &["--by", "heat"]).stderr),
        &["no metric `heat`", "operations"],
    );
}

#[test]
fn two_runs_compare_and_a_changed_source_is_said() {
    let (dir, file) = program("profile-compare", PROGRAM);
    assert!(ran(vyrn().args(["run", "--profile"]).arg(&file))
        .status
        .success());
    let base = dir.join("base.json");
    std::fs::write(&base, answer(&file, &["--json"])).unwrap();
    let base = base.to_str().unwrap();
    let same = answer(&file, &["--compare", base]);
    assert_eq!(same.lines().count(), 2, "nothing changed:\n{same}");

    std::fs::write(&file, PROGRAM.replace("words(100)", "words(200)")).unwrap();
    has(&norm(&ask(&file, &[]).stderr), &["changed since this run"]);
    assert!(ran(vyrn().args(["run", "--profile"]).arg(&file))
        .status
        .success());
    let out = ask(&file, &["--compare", base, "--by", "blocks"]);
    assert_eq!(norm(&out.stderr), "");
    let text = norm(&out.stdout);
    has(&text, &["the whole run", "+300"]);
    assert!(!text.contains("  fib"), "{text}");
}

/// The two commands name the program and so its import by different paths.
#[test]
fn a_saved_run_answers_by_any_path_to_the_program() {
    let source = "import { twice } from \"./lib\"\nfn main() -> Int64 { return twice(0) }\n";
    let (dir, file) = program("profile-path", source);
    let lib = "export fn twice(n: Int64) -> Int64 { return n * 2 }\n";
    std::fs::write(dir.join("lib.vyrn"), lib).unwrap();
    let name = file.file_name().unwrap();
    let run = ran(vyrn()
        .args(["run", "--profile"])
        .arg(name)
        .current_dir(&*dir));
    assert!(run.status.success(), "{}", norm(&run.stderr));
    assert_eq!(norm(&ask(&file, &[]).stderr), "");
}

/// Each write takes a fraction of the time between two samples.
#[test]
fn many_short_host_calls_are_the_hosts_time() {
    let source = "import { writeFile } from \"std/files\"
fn main() -> Int64 {
    let s = \"x\".repeat(200000)
    let mut i = 0
    while i < 2000 {
        let _ = writeFile(\"out.txt\", s)
        i = i + 1
    }
    return 0
}
";
    let (dir, file) = program("profile-short", source);
    let mut run = vyrn();
    run.args(["run", "--profile=time"]).arg(&file);
    let out = ran(run.current_dir(&*dir));
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let p = vyrn_lower::profile::Profile::parse(&answer(&file, &["--json"])).unwrap();
    let host = p.funcs.iter().position(|f| f.name == "(host)").unwrap();
    let (own, whole) = (p.by_func()[host].0[0], p.whole()[0]);
    assert!(own > whole / 2, "{own} of {whole}");
}

/// The host waits for the line, so the guest runs nothing and the time is the host's, under the
/// function that asked.
#[test]
fn a_wait_is_the_hosts_time_under_its_caller() {
    let (dir, file) = program("profile-time", PROGRAM);
    let mut child = vyrn()
        .args(["run", "--profile=time"])
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    // A child that ended early closed the pipe; the assertion below says why.
    let sent = stdin.write_all(b"hello\n");
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        (norm(&out.stdout).as_str(), sent.is_ok()),
        ("610\n690\n5\n", true),
        "{}\n{}",
        out.status,
        norm(&out.stderr)
    );
    has(
        &norm(&out.stderr),
        &["run: ", " ms", "  idle", "  (host)", "call tree"],
    );
    let cpu = dir.join("app.cpuprofile");
    answer(&file, &["-o", cpu.to_str().unwrap()]);
    let text = std::fs::read_to_string(&cpu).unwrap();
    vyrn_frontend::schema::parse_json(&text).unwrap_or_else(|e| panic!("{e}:\n{text}"));
    has(
        &text,
        &["\"nodes\"", "\"timeDeltas\"", "\"$vscode\"", "app.vyrn"],
    );

    // A run of counts keeps the time of the same source, so one profile answers both.
    assert!(ran(vyrn().args(["run", "--profile"]).arg(&file))
        .status
        .success());
    let heap = dir.join("app.heapprofile");
    answer(&file, &["-o", heap.to_str().unwrap()]);
    has(
        &std::fs::read_to_string(&heap).unwrap(),
        &["\"head\"", "\"selfSize\""],
    );
    answer(&file, &["--by", "time"]);
    let bad = ask(&file, &["-o", "app.txt"]);
    assert_eq!(bad.status.code(), Some(2));
    has(&norm(&bad.stderr), &[".cpuprofile or .heapprofile"]);
}

/// Each test is a root of the call tree under its own name, and a failed one is still measured.
#[test]
fn tests_are_profiled_by_name() {
    let (_dir, file) = program("profile-tests", PROGRAM);
    let out = ran(vyrn().args(["test", "--profile"]).arg(&file));
    assert_eq!(out.status.code(), Some(1), "one test fails");
    has(&norm(&out.stderr), &["run: ", "test \"fib\"", "  fib"]);
    let text = answer(&file, &["--by", "calls", "--function", "fib"]);
    has(&text, &["test \"fib\"", "test \"wrong\""]);
}

/// A trap ends the program and not its profile.
#[test]
fn a_program_that_traps_is_measured() {
    let (_dir, file) = program(
        "profile-trap",
        "fn main() -> Int64 {
    let xs = [1, 2, 3]
    let mut i = 0
    let mut t = 0
    while i < 10 {
        t = t + xs[i]
        i = i + 1
    }
    return t
}
",
    );
    let out = ran(vyrn().args(["run", "--profile"]).arg(&file));
    assert_eq!(out.status.code(), Some(1));
    has(&norm(&out.stderr), &["out of bounds", "run: ", "  main"]);
}

/// A measured run starts no worker, so a job's own work is in the tree and not a wait.
#[test]
fn a_job_is_measured_where_it_is_started() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = root.join("tests/workers/values.vyrn");
    let plain = ran(vyrn().arg("run").arg(&file));
    for how in ["--profile", "--profile=time"] {
        let out = ran(vyrn()
            .args(["run", how])
            .arg(&file)
            .env("VYRN_WORKERS", "4"));
        let said = norm(&out.stderr);
        assert_eq!(
            norm(&out.stdout),
            norm(&plain.stdout),
            "{how}: {}\n{said}",
            out.status
        );
    }
    // The jobs call `mk` once for each of nine elements.
    let calls = answer(&file, &["--by", "calls", "--rows", "1000"]);
    assert_eq!(first(&calls, "mk"), 9, "{calls}");
}

/// A system's profiler names a native binary's functions by its symbols. Windows keeps them in
/// a file beside it.
#[test]
#[cfg(unix)]
fn a_native_binary_carries_vyrns_names_for_a_system_profiler() {
    let (dir, file) = program("native-names", PROGRAM);
    let out = dir.join("app");
    let built = ran(vyrn()
        .env("VYRN_WASM_NAMES", "1")
        .env("VYRN_DEBUG_SYMBOLS", "1")
        .arg("build")
        .arg(&file)
        .arg("-o")
        .arg(&out));
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let binary = std::fs::read(&out).unwrap();
    let name = b"w2c_prog_fib\0";
    assert!(binary.windows(name.len()).any(|w| w == name));
}
