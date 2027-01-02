//! Waiting code runs: each waiting example built with the free audit prints its
//! recorded stdout when the host delivers every wait, and frees every frame and
//! every value whichever wait the host cancels. Each prints the same bytes when
//! the host replays what it delivered. The programs under
//! `tests/waits/` witness `vyrn test`'s clock, a race the host's delivery order
//! decides, a waiting export's result on every host, and released and cancelled tasks on every
//! host.

use crate::common;
use common::*;
use vyrn_cli::wasmrun::{run, Run, Wake};

fn waits_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/waits")
}

/// The module the example `name` builds to, with the free audit.
fn audited(name: &str) -> Vec<u8> {
    let dir = scratch("waits");
    let wasm = dir.join("audited.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm", name, "-o"])
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(examples_dir())
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    std::fs::read(&wasm).expect("the built module")
}

fn quiet(name: &str, replay: Option<Vec<Wake>>) -> Run {
    Run {
        argv: vec![name.to_string()],
        capture_stdout: true,
        capture_stderr: true,
        virtual_clock: true,
        replay,
        ..Default::default()
    }
}

#[test]
fn a_waiting_program_resumes_at_each_await() {
    for name in &waiting() {
        let bytes = audited(name);
        let out = run(&bytes, quiet(name, None)).expect("the module runs");
        let stem = name.trim_end_matches(".vyrn");
        let want = std::fs::read_to_string(examples_dir().join(format!("expected/{stem}.stdout")));
        assert_eq!(norm(&out.stdout), want.unwrap(), "{name}");
        assert_eq!((out.code, norm(&out.stderr)), (0, String::new()), "{name}");
    }
}

/// Each cancellation ends the task at that wait, and the free audit finds nothing
/// left: every frame on the path took the cancellation edge, and every released
/// task freed its own. A cancelled `main` exits 1 once the tasks its released
/// handles left running end; a cancelled task no handle owns ends alone, and
/// `main` exits 0. Each line printed is a line of the full run.
#[test]
fn a_cancelled_wait_releases_every_frame_on_its_path() {
    for name in &waiting() {
        cancelled_at_each_wait(name, &audited(name));
    }
}

/// A callee that grew what its caller owns leaves the caller the new memory, also when it is
/// cancelled: the caller's release would free the old memory twice otherwise.
#[test]
fn a_cancelled_callee_leaves_its_caller_what_it_grew() {
    let file = waits_dir().join("grown.vyrn");
    let name = file.to_str().expect("a path in UTF-8");
    cancelled_at_each_wait(name, &audited(name));
}

/// Runs `bytes`, the audited module of `name`, once for each of its waits, with that one cancelled.
fn cancelled_at_each_wait(name: &str, bytes: &[u8]) {
    let full = run(bytes, quiet(name, None)).expect("the module runs");
    let all = norm(&full.stdout);
    for k in 0..full.wakes.len() {
        let mut wakes = full.wakes[..=k].to_vec();
        wakes[k].status = 1;
        let out = run(bytes, quiet(name, Some(wakes))).expect("the module runs");
        let printed = norm(&out.stdout);
        let full: Vec<&str> = all.lines().collect();
        assert!(
            printed.lines().all(|l| full.contains(&l)),
            "{name} wake {k}: {printed}"
        );
        assert_eq!(norm(&out.stderr), "", "{name} wake {k}");
        assert!(
            matches!(out.code, 0 | 1),
            "{name} wake {k}: exit {}",
            out.code
        );
    }
}

/// The replay gate: each waiting example, run on the wall clock with what the host
/// delivered recorded, prints the same bytes and exits the same when the host
/// replays it.
#[test]
fn a_replay_of_the_recorded_wakes_prints_the_same_bytes() {
    for name in &waiting() {
        let bytes = audited(name);
        let wall = Run {
            virtual_clock: false,
            ..quiet(name, None)
        };
        let first = run(&bytes, wall).expect("the module runs");
        let again = run(&bytes, quiet(name, Some(first.wakes.clone()))).expect("the module runs");
        let seen = |o: &vyrn_cli::wasmrun::Outcome| (o.code, o.stdout.clone(), o.stderr.clone());
        assert_eq!(seen(&again), seen(&first), "{name}");
        assert_eq!(again.wakes, first.wakes, "{name}");
    }
}

/// A replay is a schedule the clock need not produce: delivered first, the slow timer wins
/// the race, the fast branch is cancelled where it waits, and its timer is never delivered.
#[test]
fn the_wake_a_host_delivers_first_wins_a_race() {
    let dir = scratch("waits-race");
    let wasm = dir.join("race.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm", "race.vyrn", "-o"])
        .arg(&wasm)
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let bytes = std::fs::read(&wasm).expect("the built module");
    let clock = run(&bytes, quiet("race.vyrn", None)).expect("the module runs");
    assert_eq!(norm(&clock.stdout), "second: fast after 10, held by fast\n");
    let slow = vec![Wake {
        id: 1,
        status: 0,
        reply: None,
    }];
    for _ in 0..2 {
        let out = run(&bytes, quiet("race.vyrn", Some(slow.clone()))).expect("the module runs");
        let seen = (out.code, norm(&out.stdout), norm(&out.stderr), out.wakes);
        let want = "first: slow after 50, held by slow\n".to_string();
        assert_eq!(seen, (0, want, String::new(), slow.clone()));
    }
}

/// A test that sleeps an hour passes at once: its timers run on a clock that only
/// a wake advances.
#[test]
fn a_test_sleeps_on_the_virtual_clock() {
    let begun = std::time::Instant::now();
    let out = vyrn()
        .args(["test", "longsleep.vyrn"])
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn test");
    let report = "test \"an hour's sleep\" ... ok\n\n1 passed, 0 failed\n";
    assert_eq!(
        (norm(&out.stdout), norm(&out.stderr)),
        (report.to_string(), String::new())
    );
    assert!(begun.elapsed() < std::time::Duration::from_secs(60));
}

/// A waiting lambda a specialization binds is a direct call with its own frame.
#[test]
fn a_waiting_lambda_runs_where_its_parameter_is_bound() {
    let out = vyrn()
        .args(["run", "lambda.vyrn"])
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn run");
    let seen = (out.status.code(), norm(&out.stdout), norm(&out.stderr));
    assert_eq!(seen, (Some(0), "3\n".to_string(), String::new()));
}

/// An `await` over a function value takes a function that waits and one that
/// does not, in a program that waits and in one that does not: a call into a
/// frame that does not wait finishes at its start.
#[test]
fn an_await_over_a_function_value_takes_any_function() {
    for (name, want) in [
        ("byvalue.vyrn", "206\n10\n203\n30\n"),
        ("byvalue_nowait.vyrn", "10\n30\n"),
    ] {
        let out = vyrn()
            .args(["run", name])
            .env("VYRN_LEAK_CHECK", "1")
            .current_dir(waits_dir())
            .output()
            .expect("run vyrn run");
        let seen = (out.status.code(), norm(&out.stdout), norm(&out.stderr));
        assert_eq!(seen, (Some(0), want.to_string(), String::new()), "{name}");
    }
}

/// The result types of the fork family: the type, the value a call returns (none for
/// `Unit`; a waiting `Int64` call returns its wait), how `show` prints a value `v`, and
/// what it prints.
type Forked = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);
const FORKED: [Forked; 5] = [
    ("int", "Int64", "41", r#""\{v}""#, "41"),
    ("str", "String", r#""s" + "t""#, r#""\{v}""#, "st"),
    (
        "rec",
        "P",
        r#"P { x: 3, s: "r" + "c" }"#,
        r#""\{v.x} \{v.s}""#,
        "3 rc",
    ),
    (
        "opt",
        "Option<String>",
        r#"Some("o" + "p")"#,
        r#"match v { Some(s) => "\{s}", None => "none" }"#,
        "op",
    ),
    ("unit", "Unit", "", r#""unit""#, "unit"),
];

/// A program that forks two tasks over every ordered pair of [`FORKED`] types and waits for
/// them with `form`, and what it prints. The second task's wait is the shorter.
fn fork_family(form: &str) -> (String, String) {
    let mut src =
        "import { Duration } from \"std/time/duration\"\nimport { both, race, sleep, Race, First, Second } from \"std/task\"\ntype P = { x: Int64, s: String }\n"
            .to_string();
    for (k, ty, val, show, _) in FORKED {
        let ret = |e: &str| match e {
            "" => String::new(),
            _ => format!("    return {e}\n"),
        };
        let val = if k == "int" { "ms" } else { val };
        src += &format!(
            "fn later{k}(ms: Int64) -> {ty} {{\n    await sleep(Duration.millis(ms))\n{}}}\n",
            ret(val)
        );
        src += &format!("fn show{k}(v: {ty}) -> String {{\n    return {show}\n}}\n");
    }
    let (wa, wb) = (10, 5);
    let call = |k: &str, ms: i32| format!("fork later{k}({ms})");
    let shown = |(k, .., out): &Forked, ms: i32| match *k {
        "int" => ms.to_string(),
        _ => out.to_string(),
    };
    let (mut main, mut want) = (String::new(), String::new());
    for (x, y) in FORKED
        .iter()
        .flat_map(|x| FORKED.iter().map(move |y| (x, y)))
    {
        let (a, b) = (x.0, y.0);
        let (ca, cb) = (call(a, wa), call(b, wb));
        if form == "both" {
            main += &format!("    let r{a}{b} = await both({ca}, {cb})\n    print(show{a}(r{a}{b}.first) + \" \" + show{b}(r{a}{b}.second))\n");
            want += &format!("{} {}\n", shown(x, wa), shown(y, wb));
        } else {
            main += &format!("    match await race({ca}, {cb}) {{\n        First(v) => print(\"1 \" + show{a}(v)),\n        Second(v) => print(\"2 \" + show{b}(v)),\n    }}\n");
            want += &format!("2 {}\n", shown(y, wb));
        }
    }
    (
        format!("{src}fn main() -> Int64 {{\n{main}    return 0\n}}\n"),
        want,
    )
}

/// A `both` or a `race` over two tasks of any two result types builds and runs on the engine
/// and the native route, and frees every value.
#[test]
fn a_fork_over_any_two_result_types_runs_on_both_engines() {
    let dir = scratch("waits-forks");
    for form in ["both", "race"] {
        let (src, want) = fork_family(form);
        let file = dir.join(format!("{form}.vyrn"));
        std::fs::write(&file, common::with_imports(&src)).unwrap();
        let engine = vyrn()
            .env("VYRN_LEAK_CHECK", "1")
            .arg("run")
            .arg(&file)
            .output()
            .expect("run vyrn run");
        let seen = |o: &std::process::Output| (o.status.code(), norm(&o.stdout), norm(&o.stderr));
        assert_eq!(
            seen(&engine),
            (Some(0), want.clone(), String::new()),
            "{form}"
        );
        let exe = dir.join(format!("{form}.exe"));
        let built = vyrn()
            .env("VYRN_LEAK_CHECK", "1")
            .arg("build")
            .arg(&file)
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("run vyrn build");
        assert!(built.status.success(), "{form}: {}", norm(&built.stderr));
        let native = std::process::Command::new(&exe)
            .output()
            .expect("run the binary");
        assert_eq!(seen(&native), seen(&engine), "{form} native");
    }
}

/// The exit code and the output of `o`.
fn say(o: &std::process::Output) -> String {
    let out = (o.status.code(), norm(&o.stdout), norm(&o.stderr));
    format!("exit {:?}\n{}{}", out.0, out.1, out.2)
}

/// Builds `<from>/<name>` for `target` with the free audit.
fn audited_build(from: &std::path::Path, name: &str, target: &[&str], out: &std::path::Path) {
    audited_build_with(vyrn(), from, name, target, out);
}

/// [`audited_build`] by the command `vyrn`.
fn audited_build_with(
    mut vyrn: std::process::Command,
    from: &std::path::Path,
    name: &str,
    target: &[&str],
    out: &std::path::Path,
) {
    let built = vyrn
        .arg("build")
        .args(target)
        .args([name, "-o"])
        .arg(out)
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(from)
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{name}: {}", norm(&built.stderr));
}

/// What the program `<from>/<name>` prints under `vyrn run`, with its exit code, once the native
/// build printed the same. Both carry the free audit.
pub fn on_both_engines(from: &std::path::Path, name: &str) -> String {
    on_both_engines_by(&vyrn, from, name)
}

/// [`on_both_engines`] by the command `vyrn` makes.
pub fn on_both_engines_by(
    vyrn: &dyn Fn() -> std::process::Command,
    from: &std::path::Path,
    name: &str,
) -> String {
    let _end = deadline("on_both_engines", 300);
    let dir = scratch(&format!("hosts-{}", name.trim_end_matches(".vyrn")));
    let engine = vyrn()
        .arg("run")
        .arg(from.join(name))
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(&dir)
        .output()
        .expect("run vyrn run");
    let engine = say(&engine);
    let exe = dir.join("native.exe");
    audited_build_with(vyrn(), from, name, &[], &exe);
    let native = std::process::Command::new(&exe)
        .current_dir(&dir)
        .output()
        .expect("run the binary");
    assert_eq!(say(&native), engine, "{name} native");
    engine
}

/// [`on_both_engines`], and the browser shim prints the same where node runs.
pub fn on_every_host(from: &std::path::Path, name: &str) -> String {
    let engine = on_both_engines(from, name);
    let dir = scratch(&format!("hosts-{}", name.trim_end_matches(".vyrn")));
    let Some(node) = node() else {
        eprintln!("NOTE: no node, so the shim's run of {name} is unverified on this machine");
        return engine;
    };
    let wasm = dir.join("module.wasm");
    audited_build(from, name, &["--target", "wasm"], &wasm);
    let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/wasi-min.js");
    std::fs::copy(web, dir.join("wasi-min.mjs")).expect("copy the shim");
    std::fs::write(dir.join("run.mjs"), SHIM_RUN).expect("write the runner");
    let shim = std::process::Command::new(node)
        .arg(dir.join("run.mjs"))
        .arg(&wasm)
        .output()
        .expect("node");
    assert_eq!(say(&shim), engine, "{name} shim");
    engine
}

/// A waiting export's result prints the same bytes on every host.
#[test]
fn a_waiting_export_s_result_prints_the_same_bytes_on_every_host() {
    assert_eq!(
        on_every_host(&waits_dir(), "result.vyrn"),
        "exit Some(0)
10
after 3
0.5
"
    );
}

/// A page's JavaScript calls an export back while it answers a call of a task. The task goes on
/// after its next wait, and a task it made ready runs in a step of its own.
#[test]
fn an_export_called_back_leaves_the_task_it_interrupts_as_it_was() {
    let Some(node) = node() else {
        eprintln!("NOTE: no node, so a call back into the program is unverified on this machine");
        return;
    };
    let dir = scratch("called-back");
    let wasm = dir.join("module.wasm");
    // With no free audit, which releases module state once `main` ends.
    let built = vyrn()
        .args(["build", "--target", "wasm", "called_back.vyrn", "-o"])
        .arg(&wasm)
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let web = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/wasi-min.js");
    std::fs::copy(web, dir.join("wasi-min.mjs")).expect("copy the shim");
    let run = r#"import { readFileSync } from "node:fs";
import { runVyrn } from "./wasi-min.mjs";
let calls;
const steps = [];
const extern = { ask: () => { steps.push(calls.step()); }, say: (s) => console.log(s) };
const ran = await runVyrn(readFileSync(process.argv[2]), { extern });
calls = ran.exports;
await calls.go();
await Promise.all(steps);
"#;
    std::fs::write(dir.join("run.mjs"), run).expect("write the runner");
    let out = std::process::Command::new(node)
        .arg(dir.join("run.mjs"))
        .arg(&wasm)
        .output()
        .expect("node");
    let want = "exit Some(0)\nada\nrenamed\nstep ends\ngo ends with grace\n";
    assert_eq!(say(&out), want);
}

/// A released handle leaves its task running, and `main`'s exit waits for it: a dropped
/// handle, a cleared array and a store over a handle, a `main` that ends while a task runs,
/// and a trap in a task no handle owns, which ends the program. `cancel` of a held handle
/// ends its task. Each frees every value on every host.
#[test]
fn a_released_task_runs_to_its_end_on_every_host() {
    for (name, want) in [
        (
            "released.vyrn",
            "exit Some(3)
main ends
the task runs on
",
        ),
        (
            "handles.vyrn",
            "exit Some(0)
d
joined d
b
a
c
",
        ),
        (
            "outlived.vyrn",
            "exit Some(0)
main ends
after main
",
        ),
        (
            "trapped.vyrn",
            "exit Some(1)
error: the released task trapped (trapped.vyrn:6)
",
        ),
        (
            "cancelled.vyrn",
            "exit Some(0)
u
joined u
",
        ),
        (
            "operands.vyrn",
            "exit Some(0)
s1b1a2
main ends
",
        ),
    ] {
        assert_eq!(on_every_host(&waits_dir(), name), want, "{name}");
    }
}

/// A ring wakes every task that waits at the bell, one that finds no news waits again, and a
/// cancelled wait leaves nothing at a bell nobody rings.
#[test]
fn a_bell_wakes_the_tasks_that_wait_at_it_on_every_host() {
    let want = "exit Some(3)\ngave up\n1 woke\n2 woke\n";
    assert_eq!(on_every_host(&waits_dir(), "bell.vyrn"), want);
}

/// A task in the middle of a step cannot be resumed: one that is stopped there ends at its next
/// wait and frees what it holds.
#[test]
fn a_task_that_runs_is_stopped_at_its_next_wait_on_every_host() {
    let want = "exit Some(0)
still here with 5 and 7
None
still here with 5 and 7
None
after the fork
None
";
    assert_eq!(on_every_host(&waits_dir(), "stopped.vyrn"), want);
}

/// Cancellation is explicit: a cancelled `timeout` cancels its branch in `std/task`'s code, and
/// a task cancelled under a plain await releases its handle, whose task runs on. Each frees
/// every value on every host.
#[test]
fn a_cancelled_task_cancels_only_what_its_code_cancels_on_every_host() {
    for (name, want) in [
        (
            "timedout.vyrn",
            "exit Some(0)
the branch printed nothing
",
        ),
        (
            "holder.vyrn",
            "exit Some(0)
the held task runs on
main ends
",
        ),
    ] {
        assert_eq!(on_every_host(&waits_dir(), name), want, "{name}");
    }
}

/// A trap runs no more code in its task, and the task it held runs on: under `vyrn test`, a
/// resident instance, the trap ends the holder alone. `vyrn run`, a native build and the shim
/// end the program at any trap, so this shape has no other host.
#[test]
fn a_trap_in_a_holder_leaves_its_held_task_running() {
    let out = vyrn()
        .args(["test", "trapholder.vyrn"])
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn test");
    assert!(
        out.status.success() && norm(&out.stdout).contains("1 passed, 0 failed"),
        "{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
}

/// A trap releases every handle its task held, as scope end would, and a handle a fork
/// argument moved belongs to the forked task: under `vyrn test`, a resident instance, each held
/// result is freed once, across fifty traps.
#[test]
fn a_trap_releases_the_handles_its_task_held() {
    let out = vyrn()
        .args(["test", "trapheld.vyrn"])
        .env("VYRN_LEAK_CHECK", "1")
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn test");
    assert!(
        out.status.success() && norm(&out.stdout).contains("4 passed, 0 failed"),
        "{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
}

/// A generic function that only a `test` calls has no judged body, and still waits where it
/// writes `await`.
#[test]
fn a_test_waits_for_a_generic_function() {
    let out = vyrn()
        .args(["test", "generic_in_test.vyrn"])
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn test");
    assert!(
        out.status.success() && norm(&out.stdout).contains("1 passed, 0 failed"),
        "{}{}",
        norm(&out.stdout),
        norm(&out.stderr)
    );
}

/// A call that leaves out arguments of a function that waits, waits too: a function, a method,
/// a generic one, one that waits for a function it is given, and a fork.
#[test]
fn a_call_that_leaves_arguments_out_waits() {
    assert_eq!(
        on_every_host(&waits_dir(), "defaults.vyrn"),
        "exit Some(0)
12 23 4 9 9 31
"
    );
}

/// A fork of a call whose result crosses in its words (`Option<Int64>`, a record of two
/// `Int64`), or in the parameter it returns, lands the result in the task's block on every host.
#[test]
fn a_fork_of_a_call_whose_result_crosses_in_words_runs_on_every_host() {
    assert_eq!(
        on_every_host(&waits_dir(), "forkwords.vyrn"),
        "exit Some(0)
1 2 xy 3 4 8
"
    );
}

/// A fork whose argument is a temporary, in a function that does not wait, puts the argument in
/// the task's block on every host.
#[test]
fn a_fork_takes_a_temporary_argument_on_every_host() {
    assert_eq!(
        on_every_host(&waits_dir(), "forkcopied.vyrn"),
        "exit Some(0)
main ends
ab 3 7
shown ab
"
    );
}

/// A program that waits and links the workers and the GPU, whose host functions it never calls,
/// builds and runs on every host.
#[test]
fn a_waiting_program_links_other_host_functions_on_every_host() {
    assert_eq!(
        on_every_host(&waits_dir(), "linked.vyrn"),
        "exit Some(0)\n7\n"
    );
}

/// A task cancelled while it waits in `joinOr` runs on with its child's handle and cancels the
/// child in its `Cancelled` arm. It frees every value on every host.
#[test]
fn a_cancel_aware_wait_answers_cancelled_on_every_host() {
    assert_eq!(
        on_every_host(&waits_dir(), "aware.vyrn"),
        "exit Some(0)
the parent cancelled its child
main ends
"
    );
}

const SHIM_RUN: &str = r#"import { readFile } from "node:fs/promises";
import { runVyrn } from "./wasi-min.mjs";

const r = await runVyrn(await readFile(process.argv[2]), {});
process.stdout.write(r.stdout);
process.stderr.write(r.stderr);
process.exitCode = r.exitCode;
"#;

/// A host that calls a waiting export reads the result its task returned, once the task
/// ended, and learns of a task it cancelled, which returned nothing.
#[test]
fn the_host_reads_the_result_of_a_task_it_started() {
    let dir = scratch("waits-host");
    let wasm = dir.join("result.wasm");
    let out = vyrn()
        .args(["build", "--target", "wasm", "result.vyrn", "-o"])
        .arg(&wasm)
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn build");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let module = std::fs::read(&wasm).expect("the built module");
    let (mut res, code) =
        vyrn_cli::wasmrun::start(&module, &quiet("result.vyrn", None), None).expect("start");
    assert_eq!(code, 0);
    assert_eq!(res.ask_int("later", &[4]), Ok(8));
    assert_eq!(res.ask_text("named", &[2]).as_deref(), Ok("after 2"));
    // `main` waits on operations 1 to 3, so the export's sleep is operation 4.
    let mut cancel: Vec<Wake> = (1..=3)
        .map(|id| Wake {
            id,
            status: 0,
            reply: None,
        })
        .collect();
    cancel.push(Wake {
        id: 4,
        status: 1,
        reply: None,
    });
    let (mut res, _) = vyrn_cli::wasmrun::start(&module, &quiet("result.vyrn", Some(cancel)), None)
        .expect("start");
    let got = res.ask_text("named", &[2]);
    assert!(
        got.as_ref().is_err_and(|e| e.contains("was cancelled")),
        "{got:?}"
    );
}

/// A group whose limit is below 1 traps where it is made, because `room`
/// would wait forever.
#[test]
fn a_group_with_no_room_traps_at_its_making() {
    let out = vyrn()
        .args(["run", "zerogroup.vyrn"])
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn run");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(norm(&out.stdout), "");
    assert_eq!(
        norm(&out.stderr),
        "error: validation failed for parameter `limit` of `Group.atMost`\n"
    );
}

/// A group looks at the tasks that run and not at those that returned: four times the tasks
/// cost about four times the steps, where a look at every task costs sixteen.
#[test]
fn a_group_costs_the_same_for_each_task() {
    let dir = scratch("waits-group");
    let path = dir.join("grows.vyrn");
    let src = r#"import { sleep, Group } from "std/task"
import { args } from "std/env"
import { print } from "std/io"
import { Duration } from "std/time/duration"

fn one(i: Int64) -> Int64 {
    await sleep(Duration.nanos(0))
    return i
}

fn main() -> Int64 {
    let n = Int64.parse(args()[0]) ?? 0
    let mut g: Group<Int64> = Group.atMost(8)
    for i in 0..n {
        await g.room()
        g.add(fork one(i))
    }
    let mut sum = 0
    for i in await g.join() {
        sum += i
    }
    print("\{sum == n * (n - 1) / 2}")
    return 0
}
"#;
    std::fs::write(&path, src).expect("write");
    let steps = |n: &str| -> u64 {
        let fuel = dir.join(n);
        let mut c = vyrn();
        c.arg("run").arg(&path).arg(n).env("VYRN_FUEL", &fuel);
        assert_eq!(
            say(&c.output().expect("run vyrn run")),
            "exit Some(0)\ntrue\n"
        );
        let said = std::fs::read_to_string(&fuel).expect("the fuel");
        let (_, spent) = said.trim().rsplit_once('\t').expect("a name and a number");
        spent.parse().expect("a number")
    };
    let (small, big) = (steps("1000"), steps("4000"));
    assert!(
        big < small * 5,
        "{small} steps, then {big} for four times the tasks"
    );
}

/// A program that waits shows what it printed before, though its output is a pipe: this one
/// waits for ten minutes after two lines.
#[test]
fn printed_lines_show_while_the_program_waits() {
    let _end = deadline("printed_lines_show_while_the_program_waits", 120);
    let dir = scratch("shown");
    let exe = dir.join("native.exe");
    let built = vyrn()
        .args(["build", "shown.vyrn", "-o"])
        .arg(&exe)
        .current_dir(waits_dir())
        .output()
        .expect("run vyrn build");
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let mut engine = vyrn();
    engine.args(["run", "shown.vyrn"]).current_dir(waits_dir());
    for mut c in [engine, std::process::Command::new(&exe)] {
        let mut child = c
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("start the program");
        let out = std::io::BufReader::new(child.stdout.take().expect("its output"));
        let two: Vec<String> = std::io::BufRead::lines(out)
            .take(2)
            .map(|l| l.expect("a line"))
            .collect();
        assert_eq!(two, ["main waits", "the task ends"]);
        child.kill().expect("stop it");
        child.wait().expect("its end");
    }
}

/// A task starts a generic function, whose instance says which arguments its root releases.
#[test]
fn a_fork_of_a_generic_call_runs_on_every_host() {
    let want = "exit Some(0)\nhi\n5\n1\n";
    assert_eq!(on_every_host(&waits_dir(), "forkgeneric.vyrn"), want);
}

/// A part of a literal that is made before a wait has a slot of its own until the literal takes
/// it, so a cancelled wait releases each such part once.
#[test]
fn a_call_that_waits_stands_in_a_literal_on_every_host() {
    let want = "exit Some(0)\nrecord f1 e2\nrecord e3 f4\narray 4 f6 e8\nnested f10 f12 e13\nmap 2\ntuple h18 f19 4 h16\ngone f25\nparts h23 f25 h24\nf22\ngone f22\ngone h24\ngone h23\ngone h18\ngone f19\ngone h16\ngone f17\ngone f14\ngone e15\ngone f12\ngone e13\ngone f10\ngone e11\ngone f9\ngone e5\ngone f6\ngone f7\ngone e8\ngone e3\ngone f4\ngone f1\ngone e2\ncancelled\ngone e20\ngone f1\ngone e30\nend\n";
    assert_eq!(on_every_host(&waits_dir(), "literals.vyrn"), want);
}

/// The turns of a `parallel` loop run at once also in a function that waits.
#[test]
fn a_parallel_loop_stands_in_a_function_that_waits_on_every_host() {
    let want = "exit Some(0)\n44999850000 44999850000\n";
    assert_eq!(on_every_host(&waits_dir(), "turns.vyrn"), want);
}

/// Module state lent to a call that reads it only before its first wait, whole or to a
/// function it is given, is read as the call found it.
#[test]
fn module_state_is_lent_until_the_first_wait_on_every_host() {
    let want = "exit Some(0)\n6 1\n12 1\nada 0\n60 1\n11 0\n";
    assert_eq!(on_every_host(&waits_dir(), "state.vyrn"), want);
}

/// A task that is ready runs though the host has no timer and no reply to wake the program for.
#[test]
fn a_bell_rung_before_the_first_host_wait_wakes_its_task() {
    let want = "exit Some(0)\nmain\nrung\n1\n2\n";
    assert_eq!(on_every_host(&waits_dir(), "rung_first.vyrn"), want);
}
