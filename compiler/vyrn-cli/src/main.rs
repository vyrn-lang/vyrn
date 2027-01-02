//! `vyrn`, the Vyrn driver. `COMMANDS` lists the commands.
//!
//! `--deny-warnings` (or `VYRN_DENY_WARNINGS=1`) turns any load warning into a
//! failure. Without it, warnings go to stderr and change no exit code and no
//! byte of the program's output.
//!
//! The file argument is optional when a `vyrn.von` found by walking up from
//! the current directory declares a `"main"`.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};
use vyrn_frontend::hash::QuickMap;
use vyrn_frontend::movecheck::Host;
use vyrn_frontend::project::Expansions;
use vyrn_genwasm::engine;
use vyrn_lower::insight::{self, CostFn, CostTable};
use vyrn_lower::profile::{self as measured, group, Found, Profile};
use vyrn_lower::provenance;

use vyrn_codegen::toolchain::find_clang;

mod cases;
mod coverage;
mod nativec;
mod profile;
mod remote;
mod repl;
mod testrun;
mod w2csplit;
// In the library target because `vyrn-frontend`'s tests run their programs
// through it too.
use vyrn_cli::{debugger, ops, sockets, wasmrun};

/// Whether `--version` / `-V` names this program: only among the leading
/// options. After the subcommand or file it belongs to the program being run.
fn wants_version(args: &[String]) -> bool {
    args.iter()
        .skip(1)
        .take_while(|a| a.starts_with('-'))
        .any(|a| a == "--version" || a == "-V")
}

/// How `--profile` watches a program.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Instrument {
    /// Counts in the module: the same numbers on every machine.
    Counts,
    /// Samples of the wall time of the module a plain run executes.
    Time,
}

/// The spellings of `--profile`.
const PROFILE: &[(&str, Instrument)] = &[
    ("--profile", Instrument::Counts),
    ("--profile=time", Instrument::Time),
];

/// The flags every command shares, each also set by an environment variable.
/// `real_main` takes them off the command line once; nothing else reads them
/// from the command line or the environment.
#[derive(Clone, Default)]
struct GlobalFlags {
    /// `--offline` or `VYRN_OFFLINE`: never touch the network; a lock or cache
    /// miss is an error.
    offline: bool,
    /// `--deny-warnings` or `VYRN_DENY_WARNINGS`: a load that produced warnings
    /// fails.
    deny_warnings: bool,
    /// `--native-target` or `VYRN_NATIVE_TARGET`; `None` defers to the
    /// manifest's `processor`.
    native_target: Option<NativeTarget>,
    /// `--profile` or `--profile=time`; of `run`, before the file.
    profile: Option<Instrument>,
    /// `--wasm-opt`: [`wasm_opt`] rewrites each module a build emits.
    wasm_opt: bool,
    /// Each `--set module.name=value`: a setting and its value.
    set: Vec<(String, String)>,
    /// Whether the command is `vyrn build`, which also reads the manifest's `build`.
    builds: bool,
}

impl GlobalFlags {
    /// Takes the global flags out of `args`, `args[1]` being the command.
    /// `--profile` counts only before the file, as `--version` does:
    /// `vyrn run app.vyrn --profile` is a flag for `app.vyrn`.
    ///
    /// # Errors
    ///
    /// A missing or unknown native target: printed, exit 2. It is validated
    /// here so a typo is one clear error, not a clang error.
    fn take(args: &mut Vec<String>) -> Result<GlobalFlags, ExitCode> {
        let mut take = |flag: &str| {
            let had = args.iter().any(|a| a == flag);
            args.retain(|a| a != flag);
            had
        };
        let mut flags = GlobalFlags {
            offline: take("--offline") || std::env::var("VYRN_OFFLINE").is_ok(),
            deny_warnings: take("--deny-warnings") || std::env::var("VYRN_DENY_WARNINGS").is_ok(),
            wasm_opt: take("--wasm-opt"),
            ..GlobalFlags::default()
        };
        let named = match args.iter().position(|a| a == "--native-target") {
            Some(i) => {
                let Some(v) = args.get(i + 1).cloned() else {
                    eprintln!(
                        "error: --native-target needs a value (one of: {})",
                        NativeTarget::names()
                    );
                    return Err(ExitCode::from(2));
                };
                args.drain(i..=i + 1);
                Some(("--native-target", v))
            }
            None => std::env::var("VYRN_NATIVE_TARGET")
                .ok()
                .map(|v| ("VYRN_NATIVE_TARGET", v)),
        };
        if let Some((from, v)) = named {
            let Some(t) = NativeTarget::parse(&v) else {
                eprintln!(
                    "error: unknown {from} `{v}` (expected one of: {})",
                    NativeTarget::names()
                );
                return Err(ExitCode::from(2));
            };
            flags.native_target = Some(t);
        }
        // After the file, a flag of `run` is the program's own.
        let passes = (COMMANDS.iter())
            .any(|c| matches!(c.pos, Pos::Program) && args.get(1).is_some_and(|a| a == c.name));
        let head = args
            .iter()
            .skip(2)
            .position(|a| passes && !a.starts_with('-'))
            .map_or(args.len(), |i| i + 2)
            .max(2.min(args.len()));
        let at = args.get(2.min(args.len())..head).and_then(|h| {
            let spelled = |a: &String| PROFILE.iter().find(|p| p.0 == a);
            h.iter()
                .enumerate()
                .find_map(|(i, a)| Some((i, spelled(a)?.1)))
        });
        if let Some((i, how)) = at {
            args.remove(i + 2);
            flags.profile = Some(how);
        }
        flags.builds = args.get(1).is_some_and(|a| a == "build");
        // A flag of `run` after the file is the program's own here too.
        let own = |args: &[String]| match passes {
            true => (args.iter().skip(2))
                .take_while(|a| a.starts_with('-') || a.contains('='))
                .count(),
            false => args.len().saturating_sub(2),
        };
        while let Some(i) = (args.iter().skip(2).take(own(args))).position(|a| a == "--set") {
            let given = args.get(i + 3).and_then(|v| v.split_once('='));
            let Some((at, value)) = given.map(|(a, v)| (a.to_string(), v.to_string())) else {
                eprintln!(
                    "error: --set takes a setting and its value, such as `std/log.lowest=Warn`"
                );
                return Err(ExitCode::from(2));
            };
            args.drain(i + 2..=i + 3);
            flags.set.push((at, value));
        }
        Ok(flags)
    }
}

/// The microarchitecture a native build is compiled for.
///
/// A curated set, not a passthrough `-march`: a typo would surface as a clang
/// error, and an arbitrary `-march` can turn on FMA (see
/// `native_compile_flags`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NativeTarget {
    /// The bare `x86-64` baseline: SSE2 and nothing later.
    V1,
    /// SSE3/SSSE3/SSE4.1/SSE4.2/POPCNT (Nehalem, 2009).
    V2,
    /// AVX/AVX2/BMI/FMA.
    V3,
    /// AVX-512 (F/BW/CD/DQ/VL), and everything v3 has.
    V4,
    /// `-march=native`: everything this machine has, FMA included on any
    /// recent CPU. The artifact is only guaranteed to run here.
    Native,
}

impl NativeTarget {
    /// Each target and its spelling in `--native-target` and `vyrn.von`'s
    /// `processor`.
    const ALL: [(NativeTarget, &'static str); 5] = [
        (NativeTarget::V1, "v1"),
        (NativeTarget::V2, "v2"),
        (NativeTarget::V3, "v3"),
        (NativeTarget::V4, "v4"),
        (NativeTarget::Native, "native"),
    ];

    fn parse(s: &str) -> Option<NativeTarget> {
        Self::ALL.iter().find(|t| t.1 == s).map(|t| t.0)
    }

    /// Every spelling, for a diagnostic.
    fn names() -> String {
        Self::ALL.map(|t| t.1).join(", ")
    }

    /// The `-march=` value, or `None` off x86-64.
    ///
    /// `x86-64-vN` is an error on aarch64, and clang spells AArch64's native
    /// `-mcpu=native` (unverified here: no ARM host). Off x86-64 every value is
    /// inert, not fatal, because a manifest that pins v3 for x86 CI must still
    /// build on a Mac.
    fn march(self) -> Option<&'static str> {
        if !cfg!(target_arch = "x86_64") {
            return None;
        }
        Some(match self {
            NativeTarget::V1 => "x86-64",
            NativeTarget::V2 => "x86-64-v2",
            NativeTarget::V3 => "x86-64-v3",
            NativeTarget::V4 => "x86-64-v4",
            NativeTarget::Native => "native",
        })
    }
}

/// v2, not v1: without SSE4.1, `trunc` of four Float32 lanes is four calls of
/// `truncf` (0.43x of C); SSE4.1's `roundps` makes the loop 2.1x faster.
const DEFAULT_NATIVE_TARGET: NativeTarget = NativeTarget::V2;

/// Every flag a native clang compile needs. `bench_native` and `build` both
/// call it, so the benchmark measures the binary `build` ships.
///
/// - `-O2`: clang's default is `-O0`.
/// - `-march`: see `NativeTarget`.
/// - `-ffp-contract=off`: the parity flag. With FMA, clang's default fuses
///   `a*b+c` (and wasm2c's separate `f64.mul`/`f64.add`) into one rounding,
///   a different number from wasm's. Output must be byte-identical across
///   engines. Passed unconditionally: aarch64's baseline has FMA. At v2 the
///   assembly is identical with and without it.
/// - `-falign-loops=64`: a short loop that crosses a cache line runs at two
///   thirds of its speed on x86-64, and clang's default is 16, so any change of
///   the code before a loop could move its time. Not on Windows on ARM, where
///   clang cannot write a function's unwind row with a loop so aligned in it
///   ("Failed to evaluate function length in SEH unwind info", clang 22).
/// - `-pthread`: worker threads. Win32 threads need no flag.
/// - `-mmacosx-version-min`: the oldest macOS a binary runs on, the value the
///   rustls-ffi library is built for too (`VYRN_MACOS_MIN`, `build.rs`), so ld
///   links no object built for a newer one.
fn native_compile_flags(cmd: &mut Command, target: NativeTarget) {
    cmd.args(["-O2", "-ffp-contract=off"]);
    if !cfg!(all(windows, target_arch = "aarch64")) {
        cmd.arg("-falign-loops=64");
    }
    if cfg!(target_os = "macos") {
        cmd.arg(concat!("-mmacosx-version-min=", env!("VYRN_MACOS_MIN")));
    }
    // `VYRN_DEBUG_SYMBOLS=1` keeps debug info for a symbolizer; `-g` changes
    // no codegen under -O2.
    if std::env::var_os("VYRN_DEBUG_SYMBOLS").is_some() {
        cmd.arg("-g");
    }
    if let Some(march) = target.march() {
        cmd.arg(format!("-march={march}"));
    }
    if !cfg!(windows) {
        cmd.arg("-pthread");
    }
}

/// The flags only the link step takes; clang warns about them on a compile.
/// A module that speaks TLS adds [`TLS_SYSTEM_LIBS`], and one that serves the
/// sockets of Windows. A flag two lists name is passed once, at its first place:
/// ld64 warns on a repeated library.
///
/// - `-lm`: below SSE4.1 the vector roundings scalarize to `ceilf`/`floorf`/
///   `truncf`/`rintf`, in libm on Unix. Windows links them from the UCRT by
///   default, so a Windows-only check cannot see this missing.
/// - `/STACK`: the run stack; see `trap::RUN_STACK_BYTES`.
/// - `-S`: a library can bring debug info that nobody asked for. Rust's std does, 4 MB of it.
///   On Windows it stands in a file of its own.
/// - `-lbcrypt`: `random_get` is `BCryptGenRandom`, as in
///   `vyrn-genwasm/src/wasi.rs`.
fn native_link_flags(cmd: &mut Command, uses: &nativec::Uses) {
    let own = if cfg!(windows) {
        vec![
            format!("-Wl,/STACK:{}", vyrn_frontend::trap::RUN_STACK_BYTES),
            "-lbcrypt".to_string(),
        ]
    } else {
        let plain = std::env::var_os("VYRN_DEBUG_SYMBOLS").is_none();
        let plain = plain.then(|| "-Wl,-S".to_string());
        ["-lm".to_string()].into_iter().chain(plain).collect()
    };
    let tls = TLS_SYSTEM_LIBS
        .iter()
        .filter(|_| uses.op("tls"))
        .map(|f| f.to_string());
    let sockets = (!uses.ops.is_empty() && cfg!(windows)).then(|| "-lws2_32".to_string());
    let mut flags: Vec<String> = Vec::new();
    for f in own.into_iter().chain(tls).chain(sockets) {
        if !flags.contains(&f) {
            flags.push(f);
        }
    }
    cmd.args(flags);
}

/// The compiler is allocation-bound; see `mimalloc` in `Cargo.toml`. The `allocs`
/// feature adds the per-phase counter.
#[cfg(feature = "allocs")]
#[global_allocator]
static GLOBAL: vyrn_frontend::prof::Counting<mimalloc::MiMalloc> =
    vyrn_frontend::prof::Counting(mimalloc::MiMalloc);
#[cfg(not(feature = "allocs"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    // The compiler's passes recurse over the syntax; the ~1 MB Windows
    // main-thread stack overflows on a realistic program (std/i18n).
    std::thread::Builder::new()
        .stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES)
        .spawn(|| {
            #[cfg(feature = "allocs")]
            vyrn_frontend::prof::start_allocs();
            vyrn_lower::read_documents();
            let code = real_main();
            // The phases are thread-local, so the table prints on the thread
            // that did the build.
            eprint!("{}", vyrn_frontend::prof::phase_table());
            code
        })
        .expect("failed to spawn the vyrn worker thread")
        .join()
        .unwrap_or(ExitCode::FAILURE)
}

/// A command's result. `Err` is a failure the command has already printed, so
/// `?` passes it up unchanged.
type Outcome = Result<ExitCode, ExitCode>;

fn real_main() -> ExitCode {
    // `args()` panics on an argument that is not UTF-8.
    let mut args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match dispatch(&mut args) {
        Ok(code) | Err(code) => code,
    }
}

fn dispatch(args: &mut Vec<String>) -> Outcome {
    let flags = GlobalFlags::take(args)?;
    vyrn_cli::foreign::OFFLINE.store(flags.offline, std::sync::atomic::Ordering::Relaxed);
    // Where a program runs, `--profile` measures it; elsewhere it reports the build phases, and
    // `main` prints that table.
    let runs = args
        .get(1)
        .is_some_and(|name| COMMANDS.iter().any(|c| c.profiled && c.name == name));
    match flags.profile {
        Some(Instrument::Counts) if runs => vyrn_frontend::loader::profile_on(),
        Some(Instrument::Time) if runs => vyrn_frontend::loader::names_on(),
        Some(_) => vyrn_frontend::prof::arm(),
        None => {}
    }
    // Before the usage screen, which exits 2: a package manager reads that as
    // a broken install. The release workflow checks the tag against this line.
    if wants_version(args) {
        println!("vyrn {}", env!("CARGO_PKG_VERSION"));
        return Ok(ExitCode::SUCCESS);
    }
    let Some(name) = args.get(1) else {
        eprintln!("{}", usage());
        return Err(ExitCode::from(2));
    };
    if is_help(name) {
        println!("{}", usage());
        return Ok(ExitCode::SUCCESS);
    }
    let cmd = command(name)?;
    // `run` hands its arguments to the program, `--help` among them.
    if !matches!(cmd.pos, Pos::Program) && args[2..].iter().any(|a| is_help(a)) {
        print!("{}", cmd.help());
        return Ok(ExitCode::SUCCESS);
    }
    vyrn_frontend::movecheck::declare(cmd.host);
    (cmd.run)(&Call::parse(cmd, flags, &args[2..])?)
}

/// Whether `arg` is the flag that asks for help.
fn is_help(arg: &str) -> bool {
    matches!(arg, "--help" | "-h")
}

/// The command `name` names.
///
/// # Errors
///
/// No command has the name: prints every name, exit 2.
fn command(name: &str) -> Result<&'static Cmd, ExitCode> {
    COMMANDS.iter().find(|c| c.name == name).ok_or_else(|| {
        let names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        eprintln!(
            "unknown command `{name}` (expected one of: {})",
            names.join(", ")
        );
        ExitCode::from(2)
    })
}

/// One `vyrn` command. The usage screen, the unknown-command sentence, the
/// argument parser and `docs/tooling.md`'s drift test read this row, so a
/// command or a flag is stated once.
struct Cmd {
    name: &'static str,
    /// What the command does with the programs it checks.
    host: Host,
    pos: Pos,
    flags: &'static [Flag],
    /// The usage screen's gloss of the command.
    about: &'static str,
    run: fn(&Call) -> Outcome,
    /// Whether `--profile` measures the program it runs.
    profiled: bool,
}

/// The positional arguments a command takes.
enum Pos {
    None,
    /// `[file.vyrn]`, else the manifest's `main`: [`Call::root`].
    File,
    /// `[file.vyrn]`, then the program's own arguments, verbatim. The file is
    /// the first argument or none, so a flag after it is the program's.
    Program,
    /// Exactly one, named for the usage screen.
    One(&'static str),
    /// At most one.
    Maybe(&'static str),
    /// Any number.
    Many(&'static str),
}

/// A flag: its spelling, the placeholder of its value (`None` for a switch)
/// and the usage screen's gloss (`""` when the command's gloss covers it).
struct Flag(&'static str, Option<&'static str>, &'static str);

/// The flags [`GlobalFlags::take`] reads, before or after the command.
const GLOBAL_FLAGS: &[Flag] = &[
    Flag("--offline", None, "never touch the network; a lock or cache miss is an error (also VYRN_OFFLINE=1)"),
    Flag("--deny-warnings", None, "a load warning fails the command (also VYRN_DENY_WARNINGS=1)"),
    Flag("--native-target", Some("target"), "the native build's microarchitecture, over `processor` of `build` in vyrn.von (also VYRN_NATIVE_TARGET)"),
    Flag("--profile", None, "what `run`, `test`, `serve` or `dev` executed and allocated, per function, line and call path, for `vyrn profile`; elsewhere, the time of each compile phase. Under `run` it counts only before the file, so a program can take its own"),
    Flag("--profile=time", None, "the same report of wall time, sampled on the module a plain run executes"),
    Flag("--set", Some("module.name=value"), "gives a build setting its value, such as std/log.lowest=Warn; of `run`, before the file"),
    Flag("--wasm-opt", None, "runs Binaryen's `wasm-opt -O3` over the module `build`, `bench` and `dev` emit (the `binaryen` pin, tools/, or $VYRN_WASM_OPT)"),
];

const PORT: Flag = Flag("--port", Some("N"), "default 8080; 0 lets the OS pick");
const WORKERS: Flag = Flag(
    "--workers",
    Some("N"),
    "N instances; refused if `handle` reaches module state",
);

/// A [`Cmd`] row by position, so the table reads one command to a line.
const fn cmd(
    name: &'static str,
    host: Host,
    pos: Pos,
    run: fn(&Call) -> Outcome,
    about: &'static str,
    flags: &'static [Flag],
) -> Cmd {
    Cmd {
        name,
        host,
        pos,
        flags,
        about,
        run,
        profiled: false,
    }
}

impl Cmd {
    const fn profiled(mut self) -> Cmd {
        self.profiled = true;
        self
    }
}

/// Every command, in the order of the usage screen and `docs/tooling.md`.
#[rustfmt::skip]
const COMMANDS: &[Cmd] = &[
    cmd("run", Host::Emit, Pos::Program, run_cmd, "compiles and runs; trailing args reach the program's args()", &[]).profiled(),
    cmd("check", Host::Check, Pos::File, check_cmd, "loads, checks and judges the program, runs every generator, and prints ok", &[
        Flag("--json", None, "every diagnostic as one JSON array on stdout, empty for a program with none"),
    ]),
    cmd("repl", Host::Emit, Pos::None, repl::repl_cmd, "a prompt: runs each declaration, statement and expression as it is entered, and shows the value", &[]),
    cmd("debug", Host::Emit, Pos::None, debug_cmd, "a debugger an editor drives, over the Debug Adapter Protocol on stdin and stdout: breakpoints, steps, the call stack and variables", &[]),
    cmd("fix", Host::Report, Pos::File, fix_cmd, "applies the `.copy()` a move diagnostic names, in the file given; every other fix on the menu is a decision and is refused", &[]),
    cmd("build", Host::Emit, Pos::File, build, "a native executable", &[
        Flag("-o", Some("out"), ""),
        Flag("--target", Some("wasm"), "writes the module itself, with no LLVM, clang or sysroot"),
        Flag("--quick", None, "builds in less time: every check stays in the program, also those that a proof would remove"),
        Flag("--clang", None, "builds through wasm2c and clang (needs wabt and simde under tools/, or $VYRN_WASM2C and $VYRN_SIMDE)"),
    ]),
    cmd("test", Host::Emit, Pos::Many("file|dir"), testrun::test_cmd, "runs the `test` blocks of a file, or of every file of a directory or the project, several files at a time", &[
        Flag("--name", Some("substring"), "runs the tests whose name holds it"),
        Flag("--update", None, "keeps the snapshots that differ (std/test/snapshot), and removes those no test reads"),
        Flag("--coverage", None, "prints which lines the tests ran, per file; `--reporter lcov=file` writes them for an editor or a coverage service"),
        Flag("--min-coverage", Some("percent"), "prints the coverage, and fails where fewer of the lines ran"),
        Flag("--bail", Some("N"), "stops after N failures"),
        Flag("--timeout", Some("ms"), "fails a test that runs longer, where its `@Timeout` sets no other limit"),
        Flag("--shuffle", None, "runs each file's tests in another order every time, and prints the seed"),
        Flag("--seed", Some("N"), "the order --shuffle printed, again; also chooses the values of tests that ask for some (std/test/values)"),
        Flag("--fuzz", Some("seconds"), "goes on for this long with each test that asks for values, steered towards code no run has reached; keeps what fails in `cases/`"),
        Flag("--jobs", Some("N"), "how many files run at a time (default: the machine's cores)"),
        Flag("--shard", Some("i/n"), "runs the i-th of n equal parts of the files, for CI jobs side by side"),
        Flag("--reporter", Some("name[=file]"), "list, dots or failures print as the tests run; json, junit and github write a document, to the file or standard output. May be given again"),
    ]).profiled(),
    cmd("bench", Host::Emit, Pos::File, bench_cmd, "times the root file's `bench` blocks natively", &[
        Flag("--name", Some("substring"), ""),
        Flag("--check", None, "runs each once, compiled, with no timing; excludes --json and --compare"),
        Flag("--json", None, "the machine-readable report"),
        Flag("--compare", Some("baseline.json"), "fails on a bench slower than the baseline's by the threshold"),
        Flag("--threshold", Some("factor"), "the regression factor for --compare (default 1.5)"),
        Flag("--ungate", Some("file"), "bench names, one per line, whose regressions --compare reports and does not fail"),
    ]),
    cmd("serve", Host::Emit, Pos::File, serve_cmd, "an HTTP host for `fn handle(req: Request) -> Response`", &[PORT, WORKERS]).profiled(),
    cmd("dev", Host::Emit, Pos::None, dev_cmd, "fullstack: builds vyrn.von's `client` to wasm, then serves its `server`, static files and the runtimes", &[PORT, WORKERS]).profiled(),
    cmd("profile", Host::Report, Pos::File, profile_cmd, "reports the last `--profile` run of the file without running it", &[
        Flag("--by", Some("metric"), "the metric to rank by: time, operations, calls, blocks or bytes"),
        Flag("--function", Some("name"), "one function: its callers, its callees and its lines"),
        Flag("--rows", Some("N"), "rows per table (default 10)"),
        Flag("--json", None, "the whole run as JSON, which --compare reads"),
        Flag("--compare", Some("baseline.json"), "the functions whose own share changed since the baseline"),
        Flag("-o", Some("out"), "writes a .cpuprofile (time) or .heapprofile (bytes), which VS Code opens as a flame graph"),
    ]),
    cmd("fmt", Host::Emit, Pos::Many("file.vyrn"), fmt_cmd, "the canonical formatter; no files = the project's main and its local imports", &[
        Flag("--check", None, "writes nothing and lists the files that would change"),
        Flag("--from-json", Some("file.json"), "prints the JSON file as VON instead, headed by `import type`"),
        Flag("--as", Some("Type"), "the type --from-json names (default Config)"),
        Flag("--from", Some("module"), "the module --from-json imports it from (default ./config.vyrn)"),
    ]),
    cmd("doc", Host::Report, Pos::Maybe("file|dir"), doc_cmd, "Markdown API docs", &[
        Flag("-o", Some("dir"), "default docs/api/"),
        Flag("--std", None, "documents the std modules too, or the whole std library alone"),
        Flag("--verify", None, "writes nothing and fails on drift"),
    ]),
    cmd("why", Host::Report, Pos::One("file"), why_cmd, "a module's audience, the path segment that decided it, and every import chain that reaches it", &[
        Flag("--contract", None, "which module contract governs the file, and every export's status against it"),
        Flag("--cost", None, "per line: what it allocates, copies and grows, and the checks it keeps"),
        Flag("--provenance", None, "per function returning an array: which parameter positions the result's positions read"),
        Flag("--proofs", None, "per removed check: its goal and each premise with its source"),
        Flag("--uses", Some("fn"), "with --proofs: every removed check of the program that rests on a clause of fn"),
        Flag("--postulates", None, "every clause on a declaration with no body: a fact no body proves, which every call assumes"),
        Flag("--goals", None, "every obligation of each function and theorem, by its name, and how it is met: closed, kept as a check, refused or open"),
        Flag("--axioms", Some("theorem"), "the axioms the theorem rests on, as Lean's #print axioms"),
        Flag("--capability", Some("capability"), "every import chain that pulls the capability into the artifact the file argument names"),
    ]),
    cmd("routes", Host::Report, Pos::File, routes_cmd, "the resolved wire table: every derived, pinned, hand-written and page path the router mounts, with its source", &[
        Flag("--json", None, "attaches each route's declaration from the symbol map"),
    ]),
    cmd("emit-wat", Host::Emit, Pos::File, emit_wat, "the module `build --target wasm` writes, as WAT", &[]),
    cmd("emit-lowered", Host::Report, Pos::File, emit_lowered, "the named core the emitter reads, root module only", &[]),
    cmd("emit-lean", Host::Check, Pos::File, emit_lean, "each theorem of the root module and every declaration it reaches, in Lean's export format (NDJSON), for a checker independent of Vyrn's to re-check", &[]),
    cmd("emit-gen", Host::Report, Pos::File, emit_gen, "the source of every generated module, each under a banner naming its call site", &[
        Flag("--maps", None, "each generated module's symbol map instead, one JSON document per line"),
    ]),
    cmd("new", Host::Report, Pos::One("name"), scaffold, "scaffolds vyrn.von, src/main.vyrn and .gitignore", &[]),
    cmd("add", Host::Report, Pos::One("github:|gist:|https: specifier"), add, "fetches and pins a remote module and adds it to `dependencies`", &[
        Flag("--name", Some("alias"), ""),
    ]),
    cmd("update", Host::Report, Pos::Maybe("alias|tool"), update, "re-resolves and re-pins the remote dependencies and toolchain tools", &[
        Flag("--locked", None, "reads through the existing pins and never writes the lock"),
    ]),
    cmd("vendor", Host::Report, Pos::None, vendor, "copies every locked blob into vyrn_vendor/", &[
        Flag("--check", None, "verifies each one is there and intact"),
    ]),
    cmd("deps", Host::Report, Pos::Maybe("artifact"), deps, "every declared artifact's module graph, then the toolchain", &[]),
    cmd("laws", Host::Report, Pos::Maybe("accept"), laws_cmd, "records the clauses of the project's proved modules in vyrn.lock, else std's in laws.lock; a weaker one only under `accept`", &[]),
    cmd("help", Host::Report, Pos::Maybe("command"), help_cmd, "prints this screen, or one command's part of it (also `vyrn --help` and `vyrn <command> --help`)", &[]),
];

impl Cmd {
    /// `vyrn <name> <positionals> <flags>`, for the usage screen.
    fn synopsis(&self) -> String {
        let mut line = format!("vyrn {}", self.name);
        match self.pos {
            Pos::None => {}
            Pos::File => line.push_str(" [file.vyrn]"),
            Pos::Program => line.push_str(" [file.vyrn] [args...]"),
            Pos::One(n) => line.push_str(&format!(" <{n}>")),
            Pos::Maybe(n) => line.push_str(&format!(" [{n}]")),
            Pos::Many(n) => line.push_str(&format!(" [{n} ...]")),
        }
        for f in self.flags {
            line.push_str(&f.synopsis());
        }
        line
    }

    /// The synopsis, the gloss, and each flag's gloss: this command's part of
    /// the usage screen, and what `vyrn help <name>` prints.
    fn help(&self) -> String {
        let mut out = format!("  {}\n      {}\n", self.synopsis(), self.about);
        for f in self.flags.iter().filter(|f| !f.2.is_empty()) {
            out.push_str(&format!("      {}: {}\n", f.0, f.2));
        }
        out
    }
}

impl Flag {
    /// ` [--name <value>]`.
    fn synopsis(&self) -> String {
        match self.1 {
            Some(v) => format!(" [{} <{v}>]", self.0),
            None => format!(" [{}]", self.0),
        }
    }
}

/// The usage screen: every command with its gloss and its flags' glosses, then
/// the global flags.
fn usage() -> String {
    let mut out = String::from("usage: vyrn <command> [arguments] [global flags]\n");
    for c in COMMANDS {
        out.push_str(&c.help());
    }
    out.push_str("global flags:\n");
    for f in GLOBAL_FLAGS {
        out.push_str(&format!("  {}\n      {}\n", f.synopsis().trim(), f.2));
    }
    out.push_str("  vyrn --version (also -V)");
    out
}

fn help_cmd(call: &Call) -> Outcome {
    match call.arg() {
        Some(topic) => print!("{}", command(topic)?.help()),
        None => println!("{}", usage()),
    }
    Ok(ExitCode::SUCCESS)
}

/// One command line, parsed against its [`Cmd`] row.
struct Call {
    cmd: &'static Cmd,
    flags: GlobalFlags,
    /// The file of a [`Pos::File`] or [`Pos::Program`] command, if named.
    file: Option<String>,
    /// The other positionals; a [`Pos::Program`]'s are the program's.
    pos: Vec<String>,
    /// Each flag given, with its value, in command-line order.
    given: Vec<(&'static str, Option<String>)>,
}

impl Call {
    /// Splits `rest` into the row's flags and positionals.
    ///
    /// # Errors
    ///
    /// An unknown flag, a flag with no value, or the wrong count of
    /// positionals: printed with the command's usage line, exit 2.
    fn parse(cmd: &'static Cmd, flags: GlobalFlags, rest: &[String]) -> Result<Call, ExitCode> {
        let mut call = Call {
            cmd,
            flags,
            file: None,
            pos: Vec::new(),
            given: Vec::new(),
        };
        let most = match cmd.pos {
            Pos::Program => {
                let named = rest.first().filter(|a| !a.starts_with('-'));
                call.file = named.cloned();
                call.pos = rest[named.map_or(0, |_| 1)..].to_vec();
                return Ok(call);
            }
            Pos::None => 0,
            Pos::File | Pos::One(_) | Pos::Maybe(_) => 1,
            Pos::Many(_) => usize::MAX,
        };
        let mut args = rest.iter();
        while let Some(a) = args.next() {
            match cmd.flags.iter().find(|f| f.0 == a) {
                Some(Flag(name, None, _)) => call.given.push((name, None)),
                Some(Flag(name, Some(what), _)) => match args.next() {
                    Some(v) => call.given.push((name, Some(v.clone()))),
                    None => return Err(call.refuse(&format!("{name} needs a value: <{what}>"))),
                },
                None if a.len() > 1 && a.starts_with('-') => {
                    return Err(call.refuse(&format!("unexpected argument `{a}`")))
                }
                None => call.pos.push(a.clone()),
            }
        }
        if let Some(extra) = call.pos.get(most) {
            return Err(call.refuse(&format!("unexpected argument `{extra}`")));
        }
        match cmd.pos {
            Pos::One(n) if call.pos.is_empty() => Err(call.refuse(&format!("missing <{n}>"))),
            Pos::File => {
                call.file = call.pos.pop();
                Ok(call)
            }
            _ => Ok(call),
        }
    }

    /// Prints `error: <why>` and the command's usage line; returns exit 2.
    fn refuse(&self, why: &str) -> ExitCode {
        eprintln!("error: {why}");
        eprintln!("usage: {}", self.cmd.synopsis());
        ExitCode::from(2)
    }

    /// Whether the switch `flag` was given.
    fn has(&self, flag: &str) -> bool {
        self.value_of(flag).is_some()
    }

    /// The value of `flag`; the last one when it was given twice.
    fn value(&self, flag: &str) -> Option<&str> {
        self.value_of(flag)?.as_deref()
    }

    /// The value of `flag` parsed as `T`, or `None` when it was not given.
    ///
    /// # Errors
    ///
    /// A value that does not parse: `<flag> needs <what>`, exit 2.
    fn parsed<T: std::str::FromStr>(&self, flag: &str, what: &str) -> Result<Option<T>, ExitCode> {
        self.value(flag)
            .map(|v| {
                v.parse()
                    .map_err(|_| self.refuse(&format!("{flag} needs {what}")))
            })
            .transpose()
    }

    /// `Some(value)` for a flag given; panics on a flag the row does not
    /// declare, so a misspelling fails the first test that reaches it.
    fn value_of(&self, flag: &str) -> Option<&Option<String>> {
        assert!(
            self.cmd.flags.iter().any(|f| f.0 == flag),
            "`vyrn {}` declares no flag {flag}",
            self.cmd.name
        );
        self.given.iter().rev().find(|g| g.0 == flag).map(|g| &g.1)
    }

    /// The only positional of a [`Pos::One`] or [`Pos::Maybe`] command.
    fn arg(&self) -> Option<&str> {
        self.pos.first().map(String::as_str)
    }

    /// The root file and its project: the file the command names, else the
    /// manifest's `main`.
    ///
    /// # Errors
    ///
    /// Neither exists: printed with the usage line, exit 2. The project's own
    /// errors as [`Project::of`].
    fn root(&self) -> Result<(Project, String), ExitCode> {
        let p = Project::of(self.file.as_deref(), self.flags.clone())?;
        match self.file.clone().or_else(|| p.main()) {
            Some(path) => Ok((p, path)),
            None => Err(self.refuse("no input file, and no vyrn.von with a `main` found")),
        }
    }
}

/// `vyrn check [file]`. It must predict the one thing `build` can fail to
/// finish: unbounded monomorphization, visible only while emitting (audit
/// A5.2), and a function handed to a GPU that is no kernel.
///
/// `--json` prints every diagnostic as one JSON array on stdout.
fn check_cmd(call: &Call) -> Outcome {
    let (mut p, path) = call.root()?;
    let source = read_source(&path)?;
    if !call.has("--json") {
        checks(&p, &path, &source)?;
        println!("ok");
        return Ok(ExitCode::SUCCESS);
    }
    p.json = Some(Default::default());
    let code = checks(&p, &path, &source).map_or_else(|code| code, |()| ExitCode::SUCCESS);
    let rows = p.json.take().unwrap_or_default().into_inner();
    match rows.is_empty() {
        true => println!("[]"),
        false => println!("[\n  {}\n]", rows.join(",\n  ")),
    }
    Ok(code)
}

/// What `vyrn check` asks of a file in a language of the project, each refusal said through
/// `p`: what the editor shows on it ([`vyrn_frontend::audience::input_check`]).
fn checks_input(p: &Project, path: &str) -> Result<(), ExitCode> {
    let file = dos_to_slash(path);
    let claim = vyrn_frontend::audience::language_claim(p.manifest.as_ref(), &file);
    let found = claim.as_ref().and_then(|c| {
        let engine = Some(&*engine());
        vyrn_frontend::audience::input_check(c, &file, &p.opts, &p.resolver, engine)
    });
    let mut refused = match found {
        Some(Ok(reports)) if reports.is_empty() => return Ok(()),
        Some(Ok(reports) | Err(reports)) => reports,
        None => vec![Diagnostic::error(0, 0, "check", p.unchecked(&file))],
    };
    // The module may name the file by another path, and a refusal names the written one.
    let whole = absolute(&file);
    for d in &mut refused {
        d.file.take_if(|f| absolute(f) == whole);
    }
    p.say(&refused, &file, "");
    Err(ExitCode::FAILURE)
}

/// What `vyrn check` asks of the program at `path`, each refusal said through `p`.
fn checks(p: &Project, path: &str, source: &str) -> Result<(), ExitCode> {
    if p.language(path).is_some() {
        return checks_input(p, path);
    }
    // A pass after the load refuses in text, with no line of its own.
    let passed = |r: Result<(), String>| match (r, &p.json) {
        (Err(e), Some(_)) => {
            p.say(
                &[Diagnostic::error(0, 0, "check", e)],
                &dos_to_slash(path),
                "",
            );
            Err(ExitCode::FAILURE)
        }
        (r, _) => failed(r),
    };
    let (program, world) = p.checked(path, source)?;
    passed(vyrn_codegen::check_instantiations(&program, &world))?;
    let claims = vyrn_codegen::fncode::claims(&program);
    let calls = vyrn_codegen::fncode::calls(&program);
    if claims || calls {
        vyrn_frontend::movecheck::hosted(Host::Emit, || {
            let (program, world) = p.checked(path, source)?;
            p.settle(path, &program, &world).map_err(|refused| {
                p.say(&refused, &dos_to_slash(path), "");
                ExitCode::FAILURE
            })?;
            match calls {
                true => passed(
                    p.emit(path, &program, world)
                        .and_then(|b| {
                            p.with_libraries(path, &program, b, vyrn_cli::foreign::Use::Load)
                        })
                        .map(drop),
                ),
                false => Ok(()),
            }
        })?;
    }
    keep_to_exit((program, world));
    Ok(())
}

/// Leaves `v` for the process to end with: a command that is done returns to the shell
/// sooner than it frees a whole program, node by node.
fn keep_to_exit<T>(v: T) {
    std::mem::forget(v);
}

/// A pass's `Err` printed as `error: ..`, exit 1.
fn failed<T, E: std::fmt::Display>(r: Result<T, E>) -> Result<T, ExitCode> {
    r.map_err(|e| {
        said(e);
        ExitCode::FAILURE
    })
}

/// Prints `error: {e}` and returns the line it printed.
fn said(e: impl std::fmt::Display) -> String {
    let e = format!("error: {e}\n");
    eprint!("{e}");
    e
}

/// `vyrn emit-gen [file] [--maps]`: prints the source of every generated module
/// the file reaches, each under a banner naming its call site.
///
/// `--maps` prints each module's symbol map instead, one JSON document
/// per line with the banners on stderr, so `> api.map.json` writes the file.
/// `vyrn emit-wat [file]`: the module `build --target wasm` writes and
/// `build` hands wasm2c.
fn emit_wat(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let (program, world) = p.checked(&path, &read_source(&path)?)?;
    print!(
        "{}",
        failed(p.translating(&path, &program, |t| {
            vyrn_codegen::direct::wat(&program, world, t)
        }))?
    );
    Ok(ExitCode::SUCCESS)
}

/// `vyrn emit-lean [file]`: the root module's theorems in Lean's export format,
/// and on stderr how many it wrote. Exit 1 where a theorem is refused.
fn emit_lean(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let (program, _) = p.checked(&path, &read_source(&path)?)?;
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    match vyrn_lower::theorem::export(&program, &mut out) {
        Ok(w) => eprintln!(
            "{} theorems of the root module; {} declarations, {} constants",
            program.theorems.len(),
            w.decls,
            w.constants
        ),
        Err(why) => {
            eprintln!("error: {why}");
            return Ok(ExitCode::FAILURE);
        }
    }
    std::io::Write::flush(&mut out).map_err(|e| {
        eprintln!("error: {e}");
        ExitCode::FAILURE
    })?;
    Ok(ExitCode::SUCCESS)
}

/// `vyrn emit-lowered [file]`: the form the emitter reads, for the root module
/// only. A linked program's imports are another file's answer.
fn emit_lowered(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let (program, world) = p.checked(&path, &read_source(&path)?)?;
    print!("{}", vyrn_lower::render(&program, &world, &path));
    Ok(ExitCode::SUCCESS)
}

fn emit_gen(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let root_key = dos_to_slash(&path);
    let graph = p.graph(&path, &read_source(&path)?)?;
    let mods = generated(&graph);
    if mods.is_empty() {
        eprintln!("(no generator imports in {root_key})");
    }
    if call.has("--maps") {
        let mut any = false;
        for (banner, src) in mods {
            if let Some(json) = vyrn_frontend::symbolmap::json_of(src) {
                eprintln!("// ==== {banner} ====");
                println!("{json}");
                any = true;
            }
        }
        if !any {
            eprintln!("(no generated module in {root_key} carries a symbol map)");
        }
        return Ok(ExitCode::SUCCESS);
    }
    for (banner, src) in mods {
        println!("// ==== {banner} ====");
        print!("{src}");
        if !src.ends_with('\n') {
            println!();
        }
        println!();
    }
    Ok(ExitCode::SUCCESS)
}

/// The generated modules of a graph, as `(banner, source)` in load order.
fn generated(graph: &loader::ModuleGraph) -> Vec<(&str, &str)> {
    graph
        .iter()
        .filter_map(|(key, _, gen)| Some((key.as_str(), gen.as_ref()?.source.as_str())))
        .collect()
}

use vyrn_frontend::diagnostics::{Diagnostic, Fix, Severity};
use vyrn_frontend::loader::{self, Runs};

use vyrn_frontend::manifest::{
    dos_to_slash, find as find_manifest, real_path, std_root, web_root, Manifest,
};

/// One command's project, read once: the nearest `vyrn.von` above the start
/// directory, the load options and the lock-aware resolver it implies, and the
/// global flags. Every load reports through [`Project::report`], so each one
/// saves the lock and prints its diagnostics and warnings the same way.
struct Project {
    manifest: Option<Manifest>,
    opts: loader::LoadOptions,
    /// Files, plus remotes through the lock, the cache and the network.
    resolver: remote::RemoteResolver,
    flags: GlobalFlags,
    /// The diagnostics of each load as JSON objects, for `check --json`; `None`
    /// prints them to stderr instead.
    json: Option<std::cell::RefCell<Vec<String>>>,
    /// `--clang` of `build`: clang writes the program's machine code.
    clang: bool,
    /// `--quick` of `build`: every check stays, and Vyrn's own generator writes the program.
    quick: bool,
    /// The modules go into files, not into the engine in this process.
    builds: bool,
}

impl Project {
    /// Hands `compile` what runs the translators of `program`, which this project loaded from
    /// `root`.
    fn translating<T>(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        compile: impl FnOnce(vyrn_codegen::direct::Translate<'_>) -> T,
    ) -> T {
        let (engine, root) = (engine(), dos_to_slash(root));
        compile(&|with, code| {
            let linker = (root.as_str(), &self.opts, &self.resolver as _);
            vyrn_frontend::gen::translate(program, with, code, Some(&*engine), Some(linker))
        })
    }

    /// The module of `program`, which this project loaded from `root`.
    fn compile(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        world: std::sync::Arc<vyrn_lower::World>,
    ) -> Result<Vec<u8>, String> {
        let bytes = self.bare(root, program, world)?;
        self.with_libraries(root, program, bytes, vyrn_cli::foreign::Use::Load)
    }

    /// [`Project::compile`], without how the program's libraries are built.
    fn bare(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        world: std::sync::Arc<vyrn_lower::World>,
    ) -> Result<Vec<u8>, String> {
        self.settle(root, program, &world).map_err(|refused| {
            let root = dos_to_slash(root);
            let said = |d: &Diagnostic| {
                let file = d.file.as_deref().unwrap_or(&root);
                format!("{file}:{}: {}", d.line, d.message)
            };
            refused.iter().map(said).collect::<Vec<_>>().join("\n")
        })?;
        self.emit(root, program, world)
    }

    /// [`Project::bare`], for a program whose `where` clauses about a function are settled.
    fn emit(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        world: std::sync::Arc<vyrn_lower::World>,
    ) -> Result<Vec<u8>, String> {
        let compile = match self.builds {
            true => vyrn_codegen::direct::compile,
            false => vyrn_codegen::direct::compile_to_run,
        };
        self.translating(root, program, |t| compile(program, world, t))
    }

    /// The module `bytes` of `program`, which this project loaded from `root`, with how each
    /// library of another language is built ([`vyrn_cli::foreign::with_built`]).
    fn with_libraries(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        bytes: Vec<u8>,
        use_: vyrn_cli::foreign::Use,
    ) -> Result<Vec<u8>, String> {
        // A module that only runs here as a page would.
        if self.opts.runs == Runs::Page && use_ != vyrn_cli::foreign::Use::Module {
            return Ok(bytes);
        }
        let (engine, file) = (engine(), dos_to_slash(root));
        let own = (self.manifest.as_ref()).map_or(&[][..], |m| &m.libraries);
        let dir = Path::new(&file)
            .parent()
            .filter(|d| !d.as_os_str().is_empty());
        let here = dir.unwrap_or(Path::new(".")).to_string_lossy();
        let project = (self.manifest.as_ref()).map_or(&*here, |m| m.dir.as_str());
        let from = (root, project, own);
        vyrn_cli::foreign::with_built(bytes, program, from, use_, |lib, lit| {
            let linker = (file.as_str(), &self.opts, &self.resolver as _);
            let by = (
                lib.by.0.as_str(),
                "library",
                &*format!("{}/vyrn.von", lib.by.1),
            );
            vyrn_frontend::gen::foreign_library(program, by, lit, Some(&*engine), linker)
        })
    }

    /// The WebAssembly module of `program` for a host of its own, with each library in it that can
    /// be. `given` are those that the host has.
    fn whole(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        world: std::sync::Arc<vyrn_lower::World>,
        given: &[String],
    ) -> Result<Vec<u8>, String> {
        let bytes = self.bare(root, program, world)?;
        never_waits(&bytes)?;
        calls_only(&bytes, &self.page_libraries()?)?;
        let use_ = vyrn_cli::foreign::Use::Module;
        let built = self.with_libraries(root, program, bytes.clone(), use_)?;
        let bytes = vyrn_cli::foreign::joined(&built)?.unwrap_or(bytes);
        calls_only(&bytes, given)?;
        Ok(bytes)
    }

    /// Refuses each `where` clause of `program` about its own function that does not hold.
    fn settle(
        &self,
        root: &str,
        program: &vyrn_frontend::ast::Program,
        world: &vyrn_lower::World,
    ) -> Result<(), Vec<Diagnostic>> {
        self.translating(root, program, |t| {
            vyrn_codegen::fncode::settle(program, world, t)
        })
    }

    /// The project that governs `file`'s directory, or the working directory's
    /// for `None` or a bare file name.
    ///
    /// # Errors
    ///
    /// A manifest or a lock that will not parse: printed, exit 2. A pin the
    /// compiler cannot read is not the absence of a pin, so nothing re-pins to
    /// whatever the network serves.
    fn of(file: Option<&str>, flags: GlobalFlags) -> Result<Project, ExitCode> {
        let dir = file
            .and_then(|f| Path::new(f).parent())
            .filter(|d| !d.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        Project::at(&dir, flags)
    }

    /// The project that governs `dir`. The lock sits beside the manifest, else
    /// in `dir`. Errors as [`Project::of`].
    fn at(dir: &Path, flags: GlobalFlags) -> Result<Project, ExitCode> {
        Project::read_at(dir, flags).map_err(|e| {
            said(e);
            ExitCode::from(2)
        })
    }

    /// [`Project::at`], with the error unprinted.
    fn read_at(dir: &Path, flags: GlobalFlags) -> Result<Project, String> {
        let mut manifest = find_manifest(dir)?;
        if fetched_packages(manifest.as_ref(), flags.offline)? {
            manifest = find_manifest(dir)?;
        }
        let mut opts = loader::LoadOptions {
            std_root: std_root(),
            ..Default::default()
        };
        let lock = match &manifest {
            Some(m) => {
                m.load_options(&mut opts);
                Path::new(&m.dir).join("vyrn.lock")
            }
            None => dir.join("vyrn.lock"),
        };
        let mut resolver = remote::RemoteResolver {
            lock: std::sync::Mutex::new(remote::Lock::load(lock)?),
            project_dir: manifest.as_ref().map(|m| m.dir.clone()),
            offline: flags.offline,
            seen: None,
            settings: Default::default(),
        };
        let mut given = Vec::new();
        if let Some(m) = &manifest {
            given.extend_from_slice(&m.settings);
            if flags.builds {
                given.extend_from_slice(&m.build_settings);
            }
        }
        given.extend_from_slice(&flags.set);
        if !given.is_empty() {
            let root = manifest.as_ref().map_or("", |m| m.dir.as_str());
            let settings = vyrn_frontend::settings::Settings::new(&given, root, &opts, &resolver)?;
            resolver.settings = settings;
        }
        Ok(Project {
            manifest,
            opts,
            resolver,
            flags,
            json: None,
            clang: false,
            quick: false,
            builds: false,
        })
    }

    /// The libraries of the project and of std whose functions a web page gives.
    fn page_libraries(&self) -> Result<Vec<String>, String> {
        let own = self.manifest.as_ref().map_or(&[][..], |m| &m.libraries);
        let std = vyrn_frontend::manifest::std_libraries()?;
        let given = own.iter().chain(&std).filter(|l| l.page);
        Ok(given.map(|l| l.name.clone()).collect())
    }

    /// The manifest's `main`, resolved relative to the manifest's directory.
    fn main(&self) -> Option<String> {
        let m = self.manifest.as_ref()?;
        Some(format!("{}/{}", m.dir, m.main.as_ref()?))
    }

    /// Saves the pins added since the last save. A failed write is an error:
    /// an unpinned build is not reproducible.
    fn save_lock(&self) -> Result<(), ExitCode> {
        let mut lock = remote::held(&self.resolver.lock);
        if lock.dirty {
            if let Err(e) = lock.save() {
                eprintln!("error: cannot write {}: {e}", lock.path.display());
                return Err(ExitCode::FAILURE);
            }
            lock.dirty = false;
            eprintln!("pinned new remote imports in {}", lock.path.display());
        }
        Ok(())
    }

    /// Saves the lock, then prints a load's diagnostics, or its warnings when
    /// it succeeded, to stderr before the command's own output. A diagnostic's
    /// file defaults to `root`.
    ///
    /// # Errors
    ///
    /// The load failed, or it warned under `--deny-warnings`: printed, exit 1.
    fn report<T>(
        &self,
        root: &str,
        loaded: (Result<T, Vec<Diagnostic>>, loader::Warnings),
    ) -> Result<T, ExitCode> {
        self.reported(root, loaded).map_err(|_| ExitCode::FAILURE)
    }

    /// What reads the file at `path` where it is no Vyrn program: the module a `languages`
    /// entry names, or `None` in it for plain text ([`vyrn_frontend::manifest::language_of`]).
    fn language(&self, path: &str) -> Option<Option<String>> {
        let of = vyrn_frontend::manifest::language_of;
        of(self.manifest.as_ref(), &dos_to_slash(path)).map(|(_, module)| module)
    }

    /// Why `vyrn check` says nothing of `file`, whose language states no check.
    fn unchecked(&self, file: &str) -> String {
        match self.language(file).flatten() {
            Some(m) => format!("`{m}` reads this file, and it states no grammar and no check"),
            None => "`languages` in vyrn.von leaves this file as plain text".to_string(),
        }
    }

    /// Refuses a file in another language where a command takes a Vyrn program.
    fn is_program(&self, path: &str) -> Result<(), String> {
        let Some(module) = self.language(path) else {
            return Ok(());
        };
        let why = match module {
            Some(m) => {
                format!(
                    "this file is not a Vyrn program: `{m}` reads it, and `vyrn check` checks it"
                )
            }
            None => self.unchecked(path),
        };
        Err(self.say(
            &[Diagnostic::error(0, 0, "load", why)],
            &dos_to_slash(path),
            "",
        ))
    }

    /// Hands a load's diagnostics to the reader: as [`print_diagnostics`] does, or
    /// as the objects `check --json` prints, each once.
    fn say(&self, diags: &[Diagnostic], root_key: &str, marker: &str) -> String {
        let Some(json) = &self.json else {
            return print_diagnostics(diags, root_key, &self.opts, marker);
        };
        let mut rows = json.borrow_mut();
        for row in (diags.iter()).map(|d| diagnostic_json(d, root_key, &self.opts)) {
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
        String::new()
    }

    /// [`Project::report`], with the failure as the text it printed.
    fn reported<T>(
        &self,
        root: &str,
        (result, warnings): (Result<T, Vec<Diagnostic>>, loader::Warnings),
    ) -> Result<T, String> {
        // Pins are saved even when the load failed.
        self.save_lock().map_err(|_| SEE_TERMINAL.to_string())?;
        let root_key = dos_to_slash(root);
        let t = result.map_err(|diags| self.say(&diags, &root_key, ""))?;
        let manifest = self.manifest.iter().flat_map(|m| m.language_warnings());
        let warnings: Vec<Diagnostic> = manifest.chain(warnings).collect();
        if !warnings.is_empty() {
            let text = self.say(&warnings, &root_key, "warning: ");
            if self.flags.deny_warnings {
                let n = warnings.len();
                return Err(text
                    + &said(format!(
                        "{n} warning(s) \u{2014} refused by --deny-warnings"
                    )));
            }
        }
        Ok(t)
    }

    /// Loads and checks `root`, with shared expansions so the command reads the
    /// load's World. Sound only because both walk the same nodes: `a[i]` and
    /// `for x in c` over a user container inline a projection at the access
    /// site, and side tables are keyed by node address.
    fn checked(&self, root: &str, source: &str) -> Result<Loaded, ExitCode> {
        self.checked_said(root, source, |_| {})
            .map_err(|_| ExitCode::FAILURE)
    }

    /// [`Project::checked`] for a host that calls the blocks `doors` opens.
    fn opened(
        &self,
        root: &str,
        source: &str,
        doors: &vyrn_frontend::bodies::Doors,
    ) -> Result<Loaded, ExitCode> {
        self.checked_said(root, source, |opts| opts.doors = Some(doors.clone()))
            .map_err(|_| ExitCode::FAILURE)
    }

    /// [`Project::checked`], with the failure as the text it printed, and the load's options
    /// as `host` sets them.
    fn checked_said(
        &self,
        root: &str,
        source: &str,
        host: impl FnOnce(&mut loader::LoadOptions),
    ) -> Result<Loaded, String> {
        let loaded = self.loaded(root, source, host, &|_| false)?;
        // A check that proved the program records the impls its proved
        // modules prove ([`vyrn_frontend::proved::record`]).
        let proved = &self.opts.proved;
        if !proved.is_empty() {
            let key = dos_to_slash(root);
            let rel = |m: &Option<vyrn_frontend::ast::Name>| {
                proved.relative(m.as_deref().unwrap_or(&key))
            };
            vyrn_frontend::proved::record(&loaded.0, &proved.book().path, &rel)
                .map_err(|e| said(e))?;
        }
        Ok(loaded)
    }

    /// [`Project::checked`] for a report, which also loads a program refused
    /// only for the checks a `proved` module keeps, which the report marks
    /// ([`insight::Verb::Refuses`]), and for theorems their tactics do not
    /// prove, which `why --goals` names.
    fn reported_on(&self, root: &str, source: &str) -> Result<Loaded, ExitCode> {
        use vyrn_frontend::rules::Rule;
        let marked = |d: &Diagnostic| {
            matches!(
                d.rule,
                Some(Rule::ProvedKept { .. } | Rule::TheoremUnproved { .. })
            )
        };
        (self.loaded(root, source, |_| {}, &marked)).map_err(|_| ExitCode::FAILURE)
    }

    /// Loads and checks `root` as [`Project::checked_said`] does, admitting
    /// the diagnostics `admitted` answers for ([`vyrn_lower::load_admitting`]).
    fn loaded(
        &self,
        root: &str,
        source: &str,
        host: impl FnOnce(&mut loader::LoadOptions),
        admitted: &dyn Fn(&Diagnostic) -> bool,
    ) -> Result<Loaded, String> {
        self.is_program(root)?;
        self.reported(root, self.load(root, source, host, admitted))
    }

    /// [`Project::loaded`], whose diagnostics nobody has printed yet.
    fn load(
        &self,
        root: &str,
        source: &str,
        host: impl FnOnce(&mut loader::LoadOptions),
        admitted: &dyn Fn(&Diagnostic) -> bool,
    ) -> (Result<Loaded, Vec<Diagnostic>>, loader::Warnings) {
        let mut opts = loader::LoadOptions {
            expansions: Expansions::shared(),
            ..self.opts.clone()
        };
        host(&mut opts);
        let key = dos_to_slash(root);
        let source = self.resolver.settings.apply(&key, source.to_string());
        let engine = Some(&*engine());
        vyrn_lower::load_admitting(&source, &key, &opts, &self.resolver, engine, admitted)
    }

    /// Every module `root` reaches, loaded and not checked.
    fn graph(&self, root: &str, source: &str) -> Result<loader::ModuleGraph, ExitCode> {
        self.is_program(root).map_err(|_| ExitCode::FAILURE)?;
        let key = dos_to_slash(root);
        let graph =
            loader::module_graph(source, &key, &self.opts, &self.resolver, Some(&*engine()));
        self.report(root, graph)
    }

    /// The processor to build for: the global flag, then `build.processor` of the project file,
    /// whose type refuses a word that [`NativeTarget::parse`] does not know, then the default.
    fn native_target(&self) -> NativeTarget {
        let written = (self.manifest.as_ref()).and_then(|m| NativeTarget::parse(&m.processor));
        (self.flags.native_target.or(written)).unwrap_or(DEFAULT_NATIVE_TARGET)
    }

    /// Who writes the native program of `path`: Vyrn's own generator, or clang where
    /// `--clang` asks for it, for a processor other than the default one, with debug
    /// symbols, and on a machine the generator does not know.
    ///
    /// # Errors
    ///
    /// As [`Project::native_target`].
    fn tools(&self, path: &str) -> Result<Tools, ExitCode> {
        let target = self.native_target();
        let known = target == DEFAULT_NATIVE_TARGET || !cfg!(target_arch = "x86_64");
        let symbols = std::env::var_os("VYRN_DEBUG_SYMBOLS").is_some();
        let here = vyrn_x64::target::Arch::HERE.is_some();
        Ok(match self.clang || symbols || !known || !here {
            true => Tools::ask(target, path),
            false => Tools::late(target),
        })
    }
}

/// Reads a file a command names. Unreadable: printed, exit 2.
fn read_source(path: &str) -> Result<String, ExitCode> {
    std::fs::read_to_string(path).map_err(|e| {
        eprintln!("error: cannot read {path}: {e}");
        ExitCode::from(2)
    })
}

/// `vyrn new <name>`: scaffolds vyrn.von, src/main.vyrn and .gitignore.
fn scaffold(call: &Call) -> Outcome {
    let name = call.arg().unwrap_or_default();
    // The name is interpolated raw into src/main.vyrn, where a quote, a backslash or a
    // control character would end the text.
    if name.contains('"') || name.contains('\\') || name.chars().any(char::is_control) {
        eprintln!("error: project name cannot contain `\"`, `\\`, or control characters");
        return Err(ExitCode::FAILURE);
    }
    let root = Path::new(name);
    // One call checks and creates, so two `vyrn new` cannot both pass the check.
    let parent = root.parent().filter(|p| !p.as_os_str().is_empty());
    match parent
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::create_dir(root))
    {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            eprintln!("error: `{name}` already exists");
            return Err(ExitCode::FAILURE);
        }
        Err(e) => {
            eprintln!("error: cannot create {name}: {e}");
            return Err(ExitCode::FAILURE);
        }
    }
    let manifest = "import type { Project } from \"std/project\"\n\n\
                    Project {\n    main: \"src/main.vyrn\",\n}\n";
    let main_vyrn =
        format!("import {{ print }} from \"std/io\"\n\nfn main() -> Int64 {{\n    print(\"hello from {name}\")\n    return 0\n}}\n");
    let files: &[(&str, &str)] = &[
        ("vyrn.von", manifest),
        ("src/main.vyrn", &main_vyrn),
        (".gitignore", "*.exe\n*.ll\n*.wasm\n*.shim.c\n"),
    ];
    for (rel, content) in files {
        let path = root.join(rel);
        if let Some(dir) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(dir) {
                eprintln!("error: cannot create {}: {e}", dir.display());
                return Err(ExitCode::FAILURE);
            }
        }
        if let Err(e) = std::fs::write(&path, content) {
            eprintln!("error: cannot write {}: {e}", path.display());
            return Err(ExitCode::FAILURE);
        }
    }
    println!("created {name}/ (vyrn.von, src/main.vyrn) \u{2014} try: cd {name} && vyrn run");
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why`: dispatches to the audience, `--contract`, `--cost`,
/// `--provenance` or `--capability` report. `--contract` prints the contract that governs a
/// module and the status of each of its members; it exits 1 when the file is
/// in no role.
fn why_cmd(call: &Call) -> Outcome {
    let (flags, file) = (call.flags.clone(), call.arg().unwrap_or_default());
    if let Some(cap) = call.value("--capability") {
        return why_capability(flags, cap, file);
    }
    if call.has("--cost") {
        return why_cost(flags, file);
    }
    if call.has("--proofs") {
        return why_proofs(flags, file, call.value("--uses"));
    }
    if call.has("--provenance") {
        return why_provenance(flags, file);
    }
    if call.has("--postulates") {
        return why_postulates(flags, file);
    }
    if call.has("--goals") {
        return why_goals(flags, file);
    }
    if let Some(name) = call.value("--axioms") {
        return why_axioms(flags, file, name);
    }
    if !call.has("--contract") {
        return why_audience(flags, file);
    }
    let path = match Path::new(&file).canonicalize() {
        Ok(p) => dos_to_slash(&p.to_string_lossy()),
        Err(e) => {
            eprintln!("error: cannot read {file}: {e}");
            return Err(ExitCode::from(2));
        }
    };
    let p = Project::of(Some(&path), flags)?;

    // The editor's app root, so both name the same roles.
    let app_dir =
        vyrn_frontend::manifest::app_root(Path::new(path.rsplit_once('/').map_or(".", |(d, _)| d)));
    // The manifest already read is passed in, never re-read: two readers of one
    // file are two policies when one of them fails.
    let manifest = p.manifest.as_ref();
    let roots = vyrn_frontend::manifest::role_roots(&app_dir, manifest);
    let roles = vyrn_frontend::contracts::roles_for_project(
        manifest,
        &roots,
        &p.opts,
        &p.resolver,
        Some(&*engine()),
    );
    let Some(role) = vyrn_frontend::contracts::role_for(&path, &roles) else {
        p.save_lock()?;
        println!("{path}");
        println!("  no contract: this file is in no role");
        if vyrn_frontend::contracts::is_projection(&path) {
            println!(
                "  (its stem is dotted: a projection written OVER the modules beside it, \
                 which the generator scanning that directory skips)"
            );
        }
        if roles.is_empty() {
            println!("  (the project declares no `roles` in vyrn.von, and no generator call site names a directory containing it)");
        } else {
            for r in &roles {
                println!("  role: {} -> {}:{}", r.scope, r.module, r.contract);
            }
        }
        return Ok(ExitCode::FAILURE);
    };
    let manifest = dos_to_slash(&app_dir.join("vyrn.von").to_string_lossy());
    let view = vyrn_frontend::contracts::load_role_contract(role, &manifest, &p.opts, &p.resolver);
    p.save_lock()?;
    let Some(view) = view else {
        eprintln!(
            "error: cannot resolve contract `{}:{}`",
            role.module, role.contract
        );
        return Err(ExitCode::FAILURE);
    };

    // A generator input's module is its generator's view of it, plus the
    // members its form writes.
    let input = (!path.ends_with(".vyrn"))
        .then(|| input_view(&project_claims(&app_dir, &p.opts), &path, &p));
    let (source, synthesized) = match input {
        Some(v) => v.map(|v| (v.code, v.provided)).unwrap_or_default(),
        None => (
            std::fs::read_to_string(&path).unwrap_or_default(),
            Vec::new(),
        ),
    };
    let parsed = |text: &str| {
        vyrn_frontend::lexer::lex(text)
            .ok()
            .map(|t| vyrn_frontend::parser::parse_accum(t).0)
    };
    let decl = vyrn_frontend::loader::ModuleResolver::read(&p.resolver, &view.file)
        .ok()
        .and_then(|s| parsed(&s))
        .and_then(|p| p.contracts.into_iter().find(|c| c.name == view.name));
    let (Some(mut decl), Some(module)) = (decl, parsed(&source)) else {
        eprintln!("error: cannot lex {path} or {}", view.file);
        return Err(ExitCode::FAILURE);
    };
    // The generator's `contractOf` names the module as its importer wrote it.
    decl.module = Some(view.module.as_str().into());
    // A `.vyrn` module is reflected linked, as `moduleInterface` reflects it: a
    // page that does not compile has no interface to judge. A generator input is
    // reflected from its view, which no load links.
    let interface = if !path.ends_with(".vyrn") {
        use vyrn_frontend::schema_reflect::{module_lit, Origins, Reflect};
        module_lit(
            &module,
            &Default::default(),
            &Origins::new([]),
            Reflect::Interface,
        )
    } else {
        let importer_dir = path.rsplit_once('/').map_or(".", |(d, _)| d);
        let linked = vyrn_frontend::gen::linked_module_lit(
            vyrn_frontend::schema_reflect::Reflect::Interface,
            Some(&*engine()),
            &p.resolver,
            &p.opts,
            importer_dir,
            &path,
            &path,
            &source,
            &mut Vec::new(),
        );
        match linked {
            Ok(lit) => lit,
            Err(diags) => {
                print_diagnostics(&diags, &path, &p.opts, "");
                return Err(ExitCode::FAILURE);
            }
        }
    };
    let verdict = match contract_verdict(&p, &decl, interface) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("error: std/generator/contract cannot judge {path}: {e}");
            return Err(ExitCode::FAILURE);
        }
    };

    println!("{path}");
    println!("  role: {}", role.scope);
    println!("  contract: {} ({})", view.name, view.module);
    println!("  declared in: {}", view.file);
    let mut objections = 0;
    // `checkContract` reports at most one issue per name: a member's, or that
    // of an export the contract does not name.
    let mut objection = |name: &str| {
        let (key, _, message) = verdict.issues.iter().find(|(_, at, _)| at == name)?;
        objections += 1;
        let label = match key.as_str() {
            "contract.missing" => "MISSING ",
            "contract.type" | "contract.open" => "MISMATCH",
            "contract.unknown" | "contract.unknown.didYouMean" => "UNKNOWN ",
            other => other,
        };
        Some(format!("{label}  {name}: {message}"))
    };
    // The exports `moduleInterface` reflects, in source order.
    let exports: Vec<&str> = module
        .functions
        .iter()
        .filter(|f| f.exported && !f.is_extern)
        .map(|f| f.name.as_str())
        .collect();
    for m in &view.members {
        let want = m
            .shapes
            .iter()
            .map(|s| s.spelling.as_str())
            .collect::<Vec<_>>()
            .join(" or ");
        let shape = verdict
            .matched
            .iter()
            .find(|(n, _)| *n == m.name)
            .map_or(-1, |(_, i)| *i);
        let line = if shape >= 0 {
            format!(
                "ok        {}: shape {} of {} \u{2014} {want}",
                m.name,
                shape + 1,
                m.shapes.len()
            )
        } else if synthesized.contains(&m.name) && !exports.contains(&m.name.as_str()) {
            // The file's form writes it, as a template writes a view.
            format!(
                "ok        {}: the file's form writes it \u{2014} {want}",
                m.name
            )
        } else if let Some(line) = objection(&m.name) {
            line
        } else {
            format!("default   {}: absent, optional \u{2014} {want}", m.name)
        };
        println!("  {line}");
    }
    for name in exports {
        if view.member(name).is_some() {
            continue;
        }
        let line = match (objection(name), &view.open_rule) {
            (Some(line), _) => line,
            (None, Some(rule)) => format!(
                "ok        {name}: matches the open rule \u{2014} {}",
                rule.spelling
            ),
            (None, None) => format!("ok        {name}: std/generator/contract raises no issue"),
        };
        println!("  {line}");
    }
    if objections > 0 {
        // Not a gate: the generator that consumes the module runs the same
        // check at load time.
        println!(
            "  \u{2014} {objections} objection(s); the generator that consumes this module is the gate"
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// What `std/generator/contract` says of one module: each member's matched shape
/// (`matchedMember`, -1 for none) in declaration order, and every
/// `checkContract` issue as `(key, path, message)`.
struct ContractVerdict {
    matched: Vec<(String, i64)>,
    issues: Vec<(String, String, String)>,
}

/// The program [`contract_verdict`] compiles. Each stub's body is replaced by a
/// reflection literal before the compile.
const WHY_CONTRACT_SRC: &str = r#"import { checkContract, matchedMember } from "std/generator/contract"
import { print } from "std/io"

fn whyContract() -> ContractInfo {
    return whyContract()
}

fn whyModule() -> ModuleInterface {
    return whyModule()
}

fn main() -> Int64 {
    let c = whyContract()
    let m = whyModule()
    for x in c.members {
        print("\{x.name}\t\{matchedMember(m, c, x.name)}")
    }
    for i in checkContract(m, c) {
        print("\{i.rule}\t\{i.path}\t\{i.message()}")
    }
    return 0
}
"#;

/// Asks `std/generator/contract` what a generator asks of `module`, so `why --contract`
/// states no matching rule of its own. `decl` is reflected as `contractOf`
/// reflects it, and `interface` is the `moduleInterface` literal of the module.
fn contract_verdict(
    p: &Project,
    decl: &vyrn_frontend::ast::ContractDecl,
    interface: vyrn_frontend::ast::Expr,
) -> Result<ContractVerdict, String> {
    use vyrn_frontend::ast::{Block, Id, Stmt};
    use vyrn_frontend::schema_reflect::contract_info_lit;
    let mut interface = Some(interface);
    let opts = loader::LoadOptions {
        expansions: Expansions::shared(),
        ..p.opts.clone()
    };
    let mut prog = vyrn_lower::load(
        WHY_CONTRACT_SRC,
        "why-contract.vyrn",
        &opts,
        &p.resolver,
        None,
    )
    .map_err(|d| d.first().map(|d| d.message.clone()).unwrap_or_default())?;
    for f in &mut prog.functions {
        let lit = match f.name.as_str() {
            "whyContract" => contract_info_lit(decl),
            "whyModule" => interface.take().expect("one whyModule"),
            _ => continue,
        };
        f.body = vyrn_frontend::ast::Body::Written(Block {
            id: Id::NEW,
            stmts: vec![Stmt::ret(lit, 0)],
        });
    }
    vyrn_frontend::number_again(&mut prog);
    let bytes = p.compile("why-contract.vyrn", &prog, vyrn_lower::analyze(&prog))?;
    let out = wasmrun::run(
        &bytes,
        wasmrun::Run {
            capture_stdout: true,
            capture_stderr: true,
            ..Default::default()
        },
    )?;
    if out.code != 0 {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    let mut verdict = ContractVerdict {
        matched: Vec::new(),
        issues: Vec::new(),
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        match line.split('\t').collect::<Vec<_>>()[..] {
            [name, shape] => verdict.matched.push((
                name.to_string(),
                shape.parse().map_err(|_| line.to_string())?,
            )),
            [key, at, message] => {
                verdict
                    .issues
                    .push((key.to_string(), at.to_string(), message.to_string()))
            }
            _ => return Err(format!("unexpected row `{line}`")),
        }
    }
    Ok(verdict)
}

/// `vyrn routes [file]`: the resolved wire table, with where each path came
/// from.
///
/// Rows come from two channels, and neither computes a path, so the table and
/// the mounted router cannot disagree: the symbol maps a mounting generator
/// bakes in (rpc procedures and pages), and the arguments of the program's
/// `mount(..)` call for hand-written lists ([`mounted_routes_wasm`]). A
/// hand-written row joins only on a method and path no map holds. The table
/// and `--json` print the same rows.
fn routes_cmd(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let root_key = dos_to_slash(&path);
    let source = read_source(&root_key)?;
    let graph = p.graph(&root_key, &source)?;
    // De-duplicated: a page or api directory reached through two roots, or
    // mapped by both `rpc` and `client`, states the same row twice. The first
    // located map entry gives the row its declaration.
    let mut rows: Vec<RouteRow> = Vec::new();
    for (_, src) in generated(&graph) {
        for m in vyrn_frontend::symbolmap::read(src) {
            let (Some(method), Some(path), Some(key), Some(source)) = (
                m.derived("method"),
                m.derived("path"),
                m.derived("key"),
                m.derived("source"),
            ) else {
                continue;
            };
            let row = [method, path, key, source].map(str::to_string);
            if !rows.iter().any(|r| r.fields == row) {
                // An unknown position is `line == 0 && col == 0`.
                let located = m.line != 0 || m.col != 0;
                rows.push(RouteRow {
                    fields: row,
                    origin: located.then_some(m),
                });
            }
        }
    }
    // The hand-written channel. A failure is reported and survived: the derived
    // rows above are still true.
    let opts = loader::LoadOptions {
        expansions: Expansions::shared(),
        host_calls: &["mountedRows"],
        ..p.opts.clone()
    };
    let source = p.resolver.settings.apply(&root_key, source);
    match vyrn_lower::load(&source, &root_key, &opts, &p.resolver, Some(&*engine()))
        .map_err(|d| d.first().map(|d| d.message.clone()).unwrap_or_default())
        .and_then(|program| mounted_routes_wasm(&p, &root_key, &program))
    {
        Ok(mounted) => {
            for (method, path, procedure) in mounted {
                if !rows
                    .iter()
                    .any(|x| x.fields[0] == method && x.fields[1] == path)
                {
                    rows.push(RouteRow {
                        fields: [method, path, procedure, "explicit".to_string()],
                        origin: None,
                    });
                }
            }
        }
        Err(e) => eprintln!(
            "note: only derived routes are listed \u{2014} the mounted router could not be read: {e}"
        ),
    }
    // A projection puts two methods on one path.
    rows.sort_by(|a, b| (&a.fields[1], &a.fields[0]).cmp(&(&b.fields[1], &b.fields[0])));
    if call.has("--json") {
        return Ok(routes_json(&rows));
    }
    if rows.is_empty() {
        println!("(no derived routes in {root_key})");
        return Ok(ExitCode::SUCCESS);
    }
    let width = |i: usize, head: &str| {
        rows.iter()
            .map(|r| r.fields[i].len())
            .max()
            .unwrap_or(0)
            .max(head.len())
    };
    let (w0, w1, w2) = (width(0, "method"), width(1, "path"), width(2, "procedure"));
    println!(
        "{:w0$}  {:w1$}  {:w2$}  source",
        "method", "path", "procedure"
    );
    for RouteRow {
        fields: [method, path, proc, src],
        ..
    } in &rows
    {
        println!("{method:w0$}  {path:w1$}  {proc:w2$}  {src}");
    }
    Ok(ExitCode::SUCCESS)
}

/// One row of `vyrn routes`: method, path, procedure and source, and the
/// declaration its symbol map names, if the map locates one.
struct RouteRow {
    fields: [String; 4],
    origin: Option<vyrn_frontend::symbolmap::MappedSymbol>,
}

/// `vyrn routes`'s hand-written channel: the arguments of every `mount(..)` the
/// program holds, read by running them.
///
/// A copy of the program swaps its `main` for one that prints `std/web/routes`'s
/// `mountedRows` of each call's three route lists, and runs in the embedded
/// engine with stdout captured. Each row is the method, the path, and for a
/// `Route` the procedure. A `*` row (a `surface(..)`) is dropped: the symbol
/// maps list its members.
///
/// An argument that names a local of its enclosing function cannot be lifted
/// into the new `main`, so the compile fails. A `mount` other than
/// `std/web/routes`'s four-argument one is not found.
fn mounted_routes_wasm(
    p: &Project,
    path: &str,
    program: &vyrn_frontend::ast::Program,
) -> Result<Vec<(String, String, String)>, String> {
    use vyrn_frontend::ast::{Block, Expr, Id, Stmt, Type};
    let mut prog = program.clone();
    let mut calls: Vec<Vec<Expr>> = Vec::new();
    for f in &mut prog.functions {
        vyrn_frontend::project::walk_block(f.block_mut(), &mut |e| {
            // Top-level names are unique across a linked program, so `mount` is
            // `std/web/routes`'s. Argument 0 is the request.
            if let Expr::Call { name, args, .. } = e {
                if name == "mount" && args.len() == 4 {
                    calls.push(args[1..].to_vec());
                }
            }
        });
    }
    if calls.is_empty() {
        return Ok(Vec::new());
    }
    prog.functions
        .retain(|f| !(f.name == "main" && f.module.is_none()));
    prog.tests.clear();
    prog.benches.clear();
    let mut stmts: Vec<Stmt> = calls
        .into_iter()
        .map(|args| {
            Stmt::expr(Expr::call(
                "print",
                vec![Expr::call("mountedRows", args, 0)],
                0,
            ))
        })
        .collect();
    stmts.push(Stmt::ret(Expr::int(0), 0));
    prog.functions.push(vyrn_frontend::bodies::synth_fn(
        "main".to_string(),
        Block { id: Id::NEW, stmts },
        Type::Int,
        0,
        false,
    ));
    vyrn_frontend::number_again(&mut prog);
    let bytes = p.compile(path, &prog, vyrn_lower::analyze(&prog))?;
    let out = wasmrun::run(
        &bytes,
        wasmrun::Run {
            argv: vec![path.to_string()],
            capture_stdout: true,
            capture_stderr: true,
            ..Default::default()
        },
    )?;
    if out.code != 0 {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(match vyrn_frontend::trap::split(&text).1 {
            Some(msg) => msg.to_string(),
            None => format!("the mounted router exited {}", out.code),
        });
    }
    let mut rows = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut words = line.split_whitespace();
        let (Some(method), Some(route)) = (words.next(), words.next()) else {
            continue;
        };
        if method == "*" {
            continue;
        }
        let procedure = match method {
            "SSE" | "WS" => "-",
            _ => words.next().unwrap_or("-"),
        };
        rows.push((method.to_string(), route.to_string(), procedure.to_string()));
    }
    Ok(rows)
}

/// `vyrn routes --json`: the rows `routes_cmd` collected, each with its
/// declaration, or `null` when no map locates one.
fn routes_json(rows: &[RouteRow]) -> ExitCode {
    println!("[");
    for (i, RouteRow { fields, origin }) in rows.iter().enumerate() {
        let [method, path, proc, source] = fields;
        let comma = if i + 1 == rows.len() { "" } else { "," };
        let origin = match origin {
            Some(m) => format!(
                "{{ \"file\": {}, \"line\": {}, \"col\": {}, \"name\": {} }}",
                json_str(&m.file),
                m.line,
                m.col,
                json_str(&m.decl)
            ),
            None => "null".to_string(),
        };
        println!(
            "  {{ \"method\": {}, \"path\": {}, \"procedure\": {}, \"source\": {}, \"origin\": {} }}{comma}",
            json_str(method),
            json_str(path),
            json_str(proc),
            json_str(source),
            origin
        );
    }
    println!("]");
    ExitCode::SUCCESS
}

/// A JSON string literal, quotes included, escaped by the canonical JSON
/// table. Rust's `Debug` escapes (`\u{1}`) are not valid JSON.
fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    vyrn_frontend::codec::escape_into(s, &mut out);
    out.push('"');
    out
}

/// The rows of `why --cost` for each function of the root file ([`insight::table`]), with a
/// call into another file named as an import spells it: `std/strings`, or the path from the
/// root's directory, and each proved check's row where `proofs`.
fn cost_table(
    program: &vyrn_frontend::ast::Program,
    world: &vyrn_lower::World,
    path: &str,
    proofs: bool,
) -> CostTable {
    let (std, here) = (std_root(), path.rsplit_once('/').map_or("", |(d, _)| d));
    insight::table(
        program,
        world,
        &|file| match std.as_deref().and_then(|s| file.strip_prefix(s)) {
            Some(m) => format!("std{}", m.trim_end_matches(".vyrn")),
            // `generated by syntax("./g.syntax") at m.vyrn`, as a diagnostic names it.
            None if vyrn_frontend::loader::generated_importer(file).is_some() => {
                vyrn_frontend::loader::shown_key(file, std.as_deref())
                    .replace(&format!(" at {here}/"), " at ")
            }
            None => rel_to(file, here),
        },
        proofs,
    )
}

/// `vyrn why --cost <file>`: per function of the file, the lines that allocate,
/// copy, grow a container, enter an allocating function of another file or
/// keep a check, and how many loops enclose each. Exit 0 whenever it could answer.
fn why_cost(flags: GlobalFlags, file: &str) -> Outcome {
    let (path, source, (program, world)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    // The last `vyrn run --profile` of this root, when its source and imports are the same.
    let last = match measured::load(&path, &measured::stamp(&source, &program.module_hashes)) {
        Found::Stale => {
            println!("profile: stale; the source changed since the last `vyrn run --profile`");
            None
        }
        Found::Never => None,
        // A run that only sampled counted no block.
        Found::Fresh(p) => p.metric("blocks").map(|_| p.sites()),
    };
    let (table, [alloc, grow, copy, kept, proved]) = cost_table(&program, &world, &path, false);
    for (id, shown) in table {
        if shown.is_empty() {
            continue;
        }
        let f = &program.functions[id.index()];
        println!("{}", fn_head(&program, id));
        let mut last_line = 0;
        for ((line, verb), row) in &shown {
            let num = if *line == last_line {
                String::new()
            } else {
                line.to_string()
            };
            let lp = if row.depth > 0 {
                format!("loop {}", row.depth)
            } else {
                String::new()
            };
            last_line = *line;
            let ran = match (&last, verb) {
                (Some(_), v) if !v.blocks() => String::new(),
                (None, _) => String::new(),
                (Some(sites), _) => {
                    let [blocks, bytes, ..] = sites
                        .get(&(f.name.to_string(), *line, verb.word().to_string()))
                        .copied()
                        .unwrap_or_default();
                    format!(
                        "  last run: {} blocks, {} bytes",
                        group(blocks),
                        group(bytes)
                    )
                }
            };
            println!("{num:>5}  {lp:<7}  {}{ran}", row.text(*verb));
        }
    }
    let count = |(all, lp): (usize, usize), what: &str| format!("{what} {all} ({lp} in loops)");
    println!(
        "summary: {}, {}, {}, {}, {}",
        count(alloc, "allocating rows"),
        count(grow, "growing rows"),
        count(copy, "copies"),
        count(kept, "checks kept"),
        count(proved, "checks proved"),
    );
    for v in vyrn_lower::verdict::table(&program, &world) {
        let f = &program.functions[v.id.index()];
        // The compiler declares the type of a literal, such as `"on"`: no one wrote its rule.
        let made = |ty: &str| (program.type_decls.iter()).any(|d| d.name == ty && d.line == 0);
        if ruled(&f.name).is_some_and(|(_, ty)| made(ty)) {
            continue;
        }
        let rule = rule_of(&program, &f.name);
        let proved = |n: usize| match n {
            1 => "yes, the logic kernel proves its removed check".to_string(),
            n => format!("yes, the logic kernel proves its {n} removed checks"),
        };
        let trap = match v.trap {
            Some(c) => format!("no, {}", c.text(true)),
            None => world.whole(v.id).map_or("yes".into(), proved),
        };
        let kernel = match v.kernel {
            Ok(form) => format!("yes, {}", form.text()),
            Err(u) => format!("no, {}", u.text(true)),
        };
        let name = rule.unwrap_or_else(|| program.spellings.speech(None).name(&f.name));
        println!("  {name}: trap-free: {trap}; kernel: {kernel}");
        for note in world.contract_notes(v.id) {
            println!("    {}", note.text());
        }
    }
    for (id, notes) in insight::theorems(&program, &world) {
        let name = program.functions[id.index()].name.clone();
        let name = program.spellings.speech(None).name(&name);
        for (line, note) in notes {
            println!("  {name}: line {line}: {note}");
        }
    }
    for d in program.type_decls.iter().filter(|d| d.module.is_none()) {
        for note in world.invariant_notes(&d.name) {
            println!("  type {}: {}", d.name, note.text());
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --proofs <file>`: per function of the file, each removed check
/// with its goal and each premise with its source ([`insight::proof_lines`]).
/// With `--uses fn`, every removed check of the program that rests on a clause
/// of `fn` instead. Exit 0 whenever it could answer, 1 for an unknown `fn`.
fn why_proofs(flags: GlobalFlags, file: &str, uses: Option<&str>) -> Outcome {
    let (_, _, (program, world)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    if let Some(name) = uses {
        return why_uses(&program, &world, file, name);
    }
    let (mut removed, mut inferred) = (0, 0);
    let mut head = None;
    for (id, body) in insight::root_frames(&program, &world) {
        let id = insight::declared(&program, id);
        let proofs = body.id.map(|f| world.proofs(f)).unwrap_or_default();
        if proofs.is_empty() {
            continue;
        }
        if head != Some(id) {
            println!("{}", fn_head(&program, id));
            head = Some(id);
        }
        for line in insight::proof_lines(&program, &world, body, &proofs) {
            println!("{line}");
        }
        let mut sites: Vec<_> = proofs.iter().map(|p| p.site).collect();
        sites.dedup();
        removed += sites.len();
        inferred += sites
            .iter()
            .filter(|s| {
                (proofs.iter().filter(|p| p.site == **s))
                    .any(|p| p.tree.iter().any(|l| l.src.kind.inferred()))
            })
            .count();
    }
    println!("summary: {removed} checks removed, {inferred} resting on an inferred fact");
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --goals <file>`: each obligation of the file, by its name, with its status. A
/// function's are its checks, each closed by `auto`, kept as a run-time check, or refused in
/// a `proved` module. A theorem's are the goals its tactics act on, each named by its case,
/// closed by a tactic or reduced by it to the goals it opens; a refused theorem names the goal
/// it leaves open. Exit 0 whenever it could answer.
fn why_goals(flags: GlobalFlags, file: &str) -> Outcome {
    use vyrn_frontend::symbols::After;
    use vyrn_lower::insight::Verb;
    let (path, source, (program, world)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    let (mut closed, mut kept, mut refused, mut open) = (0, 0, 0, 0);
    let (table, _) = cost_table(&program, &world, &path, true);
    for (id, rows) in table {
        let mut head = Some(fn_head(&program, id));
        for ((line, verb), row) in &rows {
            let status = match verb {
                Verb::Proves => "closed by auto",
                Verb::Keeps => "kept as a check",
                Verb::Refuses => "refused",
                _ => continue,
            };
            let n = row.items(*verb).len();
            match verb {
                Verb::Proves => closed += n,
                Verb::Keeps => kept += n,
                _ => refused += n,
            }
            if let Some(h) = head.take() {
                println!("{h}");
            }
            println!("{line:>5}  {status}: {}", row.text(*verb));
        }
    }
    let (diags, goals) = vyrn_lower::theorem::check(&program, true);
    let lines: Vec<&str> = source.lines().collect();
    for t in &program.theorems {
        let name = program.spellings.written(t.name.as_str());
        match diags.iter().find(|d| d.line == t.line) {
            Some(d) => {
                open += 1;
                println!("{}", d.message);
            }
            None if t.given_by.is_some() => {
                println!("theorem `{name}` is proved by its protocol's tactics");
            }
            None => println!("theorem `{name}` is proved"),
        }
        let own = |g: &&vyrn_frontend::symbols::TacticGoals| {
            g.case == name || g.case.starts_with(&format!("{name}."))
        };
        for g in goals.iter().filter(own) {
            let (After::Goals(after), Some(goal)) = (&g.after, g.before.first()) else {
                continue;
            };
            let word: String = (lines.get(g.from.line - 1).unwrap_or(&""))
                .chars()
                .skip(g.from.col - 1)
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let arms = (goals.iter())
                .filter(|a| a.after == After::Arm && g.from < a.from && a.to <= g.to)
                .filter(|a| {
                    a.case
                        .strip_prefix(&g.case)
                        .is_some_and(|c| c.matches('.').count() == 1)
                })
                .count();
            let status = match after.len() + 1 - g.before.len() {
                _ if arms > 0 => format!("split by `{word}` into {arms} cases"),
                0 => {
                    closed += 1;
                    format!("closed by `{word}`")
                }
                1 => format!("reduced by `{word}` to 1 goal"),
                n => format!("reduced by `{word}` to {n} goals"),
            };
            let at = format!("{}:{}", g.from.line, g.from.col);
            println!("{at:>7}  {}: {status}: `{goal}`", g.case);
        }
    }
    println!("summary: {closed} closed, {kept} kept as checks, {refused} refused, {open} open");
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --axioms <name> <file>`: the axioms the theorem `name` rests on, as Lean's
/// `#print axioms`. Exit 1 for a name that is no theorem of the file, or a refused one.
fn why_axioms(flags: GlobalFlags, file: &str, name: &str) -> Outcome {
    let (_, _, (program, _)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    let Some(t) =
        (program.theorems.iter()).find(|t| program.spellings.written(t.name.as_str()) == name)
    else {
        eprintln!("error: `--axioms` names `{name}`, and the file declares no theorem `{name}`");
        return Ok(ExitCode::from(1));
    };
    match vyrn_lower::theorem::axioms(&program, t) {
        Ok(axioms) if axioms.is_empty() => println!("theorem {name} rests on no axiom"),
        Ok(axioms) => println!("theorem {name} rests on: {}", axioms.join(", ")),
        Err(refusal) => {
            eprintln!("error: {}", refusal.message);
            return Ok(ExitCode::from(1));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --postulates`: each clause of an `intrinsic fn` the program
/// links, a builtin it may call or a built-in type's protocol member
/// declares, with its parameter where it has one, then their count.
fn why_postulates(flags: GlobalFlags, file: &str) -> Outcome {
    let (_, _, (program, _)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    let mut n = 0;
    let mut list = |f: &vyrn_frontend::ast::Function| {
        let params =
            (f.params.iter()).filter_map(|p| Some((format!(" {}", p.name), p.clause.as_ref()?)));
        let result = f.ret_clause.as_ref().map(|e| (String::new(), e));
        for (at, e) in params.chain(result) {
            let says = vyrn_frontend::core::check::spelled(e);
            println!("  intrinsic fn {}{at}: {says}", f.name);
            n += 1;
        }
    };
    program.intrinsics().iter().for_each(&mut list);
    vyrn_frontend::prelude::methods().for_each(&mut list);
    let members = vyrn_frontend::prelude::built_in_impls().iter();
    members
        .flat_map(|i| i.methods.iter().chain(&i.places))
        .for_each(&mut list);
    println!("summary: {n} postulates");
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --proofs --uses fn`: each removed check of the program whose
/// proof rests on `fn`'s parameter clauses or result clause, then under
/// `inferred` each that rests on what the compiler inferred of `fn`.
fn why_uses(
    program: &vyrn_frontend::ast::Program,
    world: &vyrn_lower::World,
    root: &str,
    name: &str,
) -> Outcome {
    let Some(target) = (program.functions.iter())
        .find(|f| program.spellings.written(&f.name) == name)
        .and_then(|f| world.fn_id(&f.name))
    else {
        eprintln!("error: `--uses` names `{name}`, and the program declares no function `{name}`");
        return Ok(ExitCode::from(1));
    };
    let (mut stated, mut inferred) = (Vec::new(), Vec::new());
    for i in 0..world.fn_rows().len() {
        let id = vyrn_frontend::ast::FnId::nth(i);
        let Some(body) = world.body_at(id) else {
            continue;
        };
        let fname = program
            .spellings
            .written(&world.fn_rows()[i].name)
            .to_string();
        let file = dos_to_slash(body.file.as_deref().unwrap_or(root));
        for p in world.proofs(id) {
            use vyrn_lower::facts::Premise;
            let rests = |l: &&vyrn_lower::elide::Line| match l.src.kind {
                Premise::Clause(_) => id == target,
                Premise::Ensures(f) | Premise::Summary(f) => f == Some(target),
                _ => false,
            };
            let Some(l) = p.tree.iter().find(rests) else {
                continue;
            };
            let goal = p.goal.as_deref().unwrap_or("no path reaches it");
            let row = format!(
                "{file}:{}  {fname}  {goal}  rests on {}",
                p.site.line, l.fact
            );
            match l.src.kind.inferred() {
                true => inferred.push(row),
                false => stated.push(row),
            }
        }
    }
    stated.iter().for_each(|r| println!("{r}"));
    if !inferred.is_empty() {
        println!("inferred");
        inferred.iter().for_each(|r| println!("{r}"));
    }
    Ok(ExitCode::SUCCESS)
}

/// The canonical path of `file`, the source a `why` report reads, and the
/// program checked from it. A generator input's source is its generator's
/// view of it.
fn why_checked(flags: GlobalFlags, file: &str) -> Result<(String, String, Loaded), ExitCode> {
    let path = match Path::new(file).canonicalize() {
        Ok(p) => dos_to_slash(&p.to_string_lossy()),
        Err(e) => {
            eprintln!("error: cannot read {file}: {e}");
            return Err(ExitCode::from(2));
        }
    };
    let raw = read_source(&path)?;
    let p = Project::of(Some(&path), flags)?;
    let source = if path.ends_with(".vyrn") {
        raw
    } else {
        let dir = Path::new(&path).parent().unwrap_or(Path::new("."));
        let claims = project_claims(&vyrn_frontend::manifest::app_root(dir), &p.opts);
        input_view(&claims, &path, &p)
            .map(|v| v.code)
            .unwrap_or_default()
    };
    let loaded = p.reported_on(&path, &source)?;
    Ok((path, source, loaded))
}

/// `fn name(param: Type, ..) -> Type` of the source function `id`, in the
/// program's spellings.
fn fn_head(program: &vyrn_frontend::ast::Program, id: vyrn_frontend::ast::FnId) -> String {
    let f = &program.functions[id.index()];
    if let Some(rule) = rule_of(program, &f.name) {
        return rule;
    }
    let mut tys: Vec<&vyrn_frontend::ast::Type> = f.params.iter().map(|p| &p.ty).collect();
    tys.push(&f.ret);
    let sp = program.spellings.speech(None).sentence(&tys, &[&f.name]);
    let params: Vec<String> = (f.params.iter())
        .map(|p| format!("{}: {}", p.name, sp.ty(&p.ty)))
        .collect();
    format!(
        "fn {}({}) -> {}",
        sp.name(&f.name),
        params.join(", "),
        sp.ty(&f.ret)
    )
}

/// A `where` type's predicate or check function as a reader names it: `the rule of `T``,
/// `the check of `T``; `None` for any other function.
fn rule_of(program: &vyrn_frontend::ast::Program, name: &str) -> Option<String> {
    let (what, ty) = ruled(name)?;
    Some(format!("the {what} of `{}`", program.spellings.written(ty)))
}

/// The `where` type whose predicate or check function is `name`, with which of the two it is.
fn ruled(name: &str) -> Option<(&'static str, &str)> {
    use vyrn_frontend::ctor;
    match name.strip_prefix(ctor::PRED_PREFIX) {
        Some(ty) => Some(("rule", ty)),
        None => match name.strip_prefix(ctor::RULE_PREFIX) {
            Some(of) => Some(("rule", of.split_once('$')?.1)),
            None => Some(("check", name.strip_prefix(ctor::CTOR_PREFIX)?)),
        },
    }
}

/// `vyrn why --provenance <file>`: per function of the file that returns an
/// array, which parameter positions the result's positions read
/// ([`provenance::table`]). Exit 0 whenever it could answer.
fn why_provenance(flags: GlobalFlags, file: &str) -> Outcome {
    let (_, _, (program, world)) = why_checked(flags, file)?;
    println!("{}", dos_to_slash(file));
    for (id, body, p) in provenance::table(&program, &world) {
        println!("{}", fn_head(&program, id));
        let name = |n: vyrn_frontend::core::Name| body.names[n.index()].source.clone();
        println!("  result: {}", p.text(&name));
    }
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why <file>`: the audience of a module, the path segment that decided
/// it, and every import chain that reaches it. Exit 0 whenever it could answer,
/// 2 only when the file cannot be read.
fn why_audience(flags: GlobalFlags, file: &str) -> Outcome {
    let Some(path) = real_path(file) else {
        eprintln!("error: cannot read {file}");
        return Err(ExitCode::from(2));
    };
    let p = Project::of(Some(&path), flags)?;
    let app_slash = match &p.manifest {
        Some(m) => m.dir.clone(),
        None => path.rsplit_once('/').map_or(".", |(d, _)| d).to_string(),
    };
    let map = p.manifest.as_ref().and_then(|m| m.audience.as_ref());

    println!("{path}");
    // A module that names its importers has no other audience; no manifest has a say.
    let named = std::fs::read_to_string(&path).ok().and_then(|text| {
        let tokens = vyrn_frontend::lexer::lex(&text).ok()?;
        let to = vyrn_frontend::parser::parse_accum(tokens).0.module_to;
        let named: Vec<String> = to.iter().map(|m| format!("`{m}`")).collect();
        (!named.is_empty()).then(|| named.join(", "))
    });
    match (&named, &map) {
        (Some(who), _) => println!("  audience: {who}, named by its `export module to`"),
        (None, Some(map)) => {
            let v = vyrn_frontend::audience::audience_of(&path, map, &mut |p| map.real(p));
            println!(
                "  audience: {} \u{2014} {}",
                v.audience.phrase(),
                v.because()
            );
        }
        (None, None) => {
            println!(
                "  audience: universal \u{2014} this project declares no `audience` in vyrn.von, \
                 so every module is universal and no import is rejected"
            );
        }
    }

    // Read off the sources, with no load: the file asked about may be the one
    // that does not compile.
    let edges = project_imports(Path::new(&app_slash), &p);
    let chains = import_chains(&path, &edges);
    if chains.is_empty() {
        println!("  imported by: nothing in this project reaches it");
    } else {
        println!("  imported by:");
        for chain in &chains {
            let pretty: Vec<String> = chain.iter().map(|p| rel_to(p, &app_slash)).collect();
            println!("    {}", pretty.join(" -> "));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `vyrn why --capability <cap> <entry-or-artifact-name>`: every import chain
/// that pulls a capability into one artifact's closure. The floor's refusal
/// shows only the shortest.
///
/// It walks the linked graph (`loader::capability_graph`), not the files on
/// disk, because a generated module can carry a capability too. The load runs
/// with the fence and the floor disarmed, so it answers for a refused tree.
/// Exit 0 whenever it could answer, 2 for an unknown capability or an argument
/// that names no artifact.
fn why_capability(flags: GlobalFlags, cap: &str, name: &str) -> Outcome {
    use vyrn_frontend::floor::{self, Capability};
    let Some(cap) = Capability::parse(cap) else {
        let known = Capability::ALL.map(Capability::name).join(", ");
        eprintln!("error: unknown capability `{cap}` (expected one of: {known})");
        return Err(ExitCode::from(2));
    };
    // An entry's path or an artifact's name. File identity first, so two
    // spellings of one file name one artifact.
    let path = real_path(name);
    let p = Project::of(path.as_deref(), flags)?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: no vyrn.von found upward from `{name}`");
        return Err(ExitCode::from(2));
    };
    let Some(map) = manifest.artifacts.as_ref() else {
        eprintln!(
            "error: {}/vyrn.von declares no artifacts, so nothing in this project has a target",
            manifest.dir
        );
        return Err(ExitCode::from(2));
    };
    let artifact = path
        .as_deref()
        .and_then(|p| map.artifact_for(p))
        .or_else(|| map.list.iter().find(|a| a.name == name));
    let Some(artifact) = artifact else {
        let declared: Vec<&str> = map.list.iter().map(|a| a.name.as_str()).collect();
        eprintln!(
            "error: `{name}` is neither an artifact entry point nor an artifact name in \
             {}/vyrn.von (declared: {})",
            manifest.dir,
            declared.join(", ")
        );
        return Err(ExitCode::from(2));
    };

    println!("{}", artifact.entry);
    let has = floor::capabilities(artifact.target).contains(&cap);
    println!(
        "  artifact: `{}` ({}) \u{2014} target `{}` {}",
        artifact.name,
        artifact.target,
        artifact.target,
        if has {
            format!("has `{}`", cap.name())
        } else {
            format!("has {}", cap.absence())
        }
    );

    let opts = loader::LoadOptions {
        audience: None,
        artifacts: None,
        ..p.opts.clone()
    };
    let source = read_source(&artifact.entry)?;
    let graph = loader::capability_graph(
        &source,
        &artifact.entry,
        &opts,
        &p.resolver,
        Some(&*engine()),
    );
    p.save_lock()?;
    let (graph, root_key) = match graph {
        Ok(g) => g,
        Err(diags) => {
            eprintln!("error: cannot link artifact `{}`", artifact.name);
            for d in diags.iter().take(3) {
                eprintln!(
                    "  {}: {}",
                    d.shown_file(&artifact.entry, opts.std_root.as_deref()),
                    d.message
                );
            }
            return Err(ExitCode::from(2));
        }
    };
    let edges: Vec<(String, String)> = graph
        .iter()
        .flat_map(|(k, imports, _)| imports.iter().map(|t| (k.clone(), t.clone())))
        .collect();

    let mut found = false;
    let mut seen: Vec<(&str, &str)> = Vec::new();
    for (module, _, carried) in &graph {
        for c in carried.iter().filter(|c| c.cap == cap) {
            let key = (module.as_str(), c.carrier.as_str());
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            found = true;
            println!(
                "  `{}` needs `{}` \u{2014} {}:{}",
                c.carrier,
                cap.name(),
                map.display_path(module),
                c.line
            );
            // A module the loader injected has no importer; its chain is the
            // entry and it, the floor's rule.
            let mut chains = chains_from(&root_key, module, &edges);
            if chains.is_empty() && module != &root_key {
                chains = vec![vec![root_key.clone(), module.clone()]];
            }
            for chain in chains {
                let pretty: Vec<String> = chain.iter().map(|p| map.display_path(p)).collect();
                println!("    {}", pretty.join(" -> "));
            }
        }
    }
    if !found {
        println!(
            "  nothing in artifact `{}`'s closure needs `{}`",
            artifact.name,
            cap.name()
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Bounds on both import walks: an exhaustive enumeration of a real graph does
/// not return.
const MAX_CHAINS: usize = 24;
const MAX_DEPTH: usize = 12;

/// Every simple path forward from `entry` to `target` in the import graph, the
/// entry first. Empty when `target` is not in the artifact's closure at all.
fn chains_from(entry: &str, target: &str, edges: &[(String, String)]) -> Vec<Vec<String>> {
    fn walk(
        node: &str,
        target: &str,
        edges: &[(String, String)],
        seen: &mut Vec<String>,
        out: &mut Vec<Vec<String>>,
    ) {
        if out.len() >= MAX_CHAINS || seen.len() >= MAX_DEPTH {
            return;
        }
        if node == target {
            out.push(seen.clone());
            return;
        }
        for (from, to) in edges {
            if from != node || seen.iter().any(|s| s == to) {
                continue;
            }
            seen.push(to.clone());
            walk(to, target, edges, seen, out);
            seen.pop();
        }
    }
    let mut out = Vec::new();
    walk(entry, target, edges, &mut vec![entry.to_string()], &mut out);
    out
}

/// `path` relative to `base`, for printing.
fn rel_to(path: &str, base: &str) -> String {
    path.strip_prefix(base)
        .map(|r| r.trim_start_matches('/').to_string())
        .unwrap_or_else(|| path.to_string())
}

/// Every file under `dir` with one of the extensions `exts`, or any file when
/// `exts` is empty, as sorted slash paths. What is not the project's
/// ([`vyrn_frontend::manifest::holds_no_source`]) is skipped.
fn files_under(dir: &Path, exts: &[&str]) -> Vec<String> {
    fn walk(dir: &Path, exts: &[&str], out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let (p, name) = (e.path(), e.file_name());
            let name = name.to_string_lossy();
            if p.is_dir() {
                if !vyrn_frontend::manifest::holds_no_source(&name) {
                    walk(&p, exts, out);
                }
            } else if exts.is_empty() || p.extension().is_some_and(|x| exts.iter().any(|e| x == *e))
            {
                out.push(dos_to_slash(&p.to_string_lossy()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, exts, &mut out);
    out.sort();
    out
}

/// Every `importer -> imported` edge in a project, resolved with the loader's
/// own `resolve_spec`.
///
/// A generator import contributes an edge to every project source its
/// `audience::Claim` covers, or to the file it names.
fn project_imports(app_dir: &Path, p: &Project) -> Vec<(String, String)> {
    let opts = &p.opts;
    let mut files: Vec<(String, String)> = files_under(app_dir, &["vyrn"])
        .into_iter()
        .filter_map(|path| Some((path.clone(), std::fs::read_to_string(&path).ok()?)))
        .collect();
    // Every generator input a claim covers, read through its generator's view.
    let claims = project_claims(app_dir, opts);
    for path in files_under(app_dir, &[]) {
        if path.ends_with(".vyrn") {
            continue;
        }
        if let Some(view) = input_view(&claims, &path, p) {
            files.push((path, view.code));
        }
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (path, body) in &files {
        let Ok(tokens) = vyrn_frontend::lexer::lex(body) else {
            continue;
        };
        let (program, _) = vyrn_frontend::parser::parse_accum(tokens);
        for imp in &program.imports {
            let vyrn_frontend::ast::ImportSource::Path(spec) = &imp.source else {
                continue;
            };
            let Ok(resolved) = vyrn_frontend::loader::resolve_spec(spec, path, opts) else {
                continue;
            };
            let stripped = resolved.strip_suffix(".vyrn").unwrap_or(&resolved);
            if Path::new(stripped).is_dir() {
                for (kid, _) in &files {
                    if kid.starts_with(&format!("{stripped}/")) {
                        out.push((path.clone(), kid.clone()));
                    }
                }
            } else {
                out.push((path.clone(), resolved));
            }
        }
        for claim in vyrn_frontend::audience::claims(path, &program, opts) {
            let before = out.len();
            for (kid, _) in &files {
                if claim.covers(kid) {
                    out.push((path.clone(), kid.clone()));
                }
            }
            if out.len() == before && Path::new(&claim.target).is_file() {
                out.push((path.clone(), claim.target));
            }
        }
    }
    // Key both ends by `real_path`, as audience is decided: on Windows
    // `../Server/store` and `../server/store` name one file.
    for (from, to) in out.iter_mut() {
        if let Some(p) = real_path(from) {
            *from = p;
        }
        if let Some(p) = real_path(to) {
            *to = p;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Every import chain reaching `target`, each starting at a module nothing else
/// imports (a composition root).
fn import_chains(target: &str, edges: &[(String, String)]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    // `seen` is the path so far, target first.
    fn back(
        node: &str,
        edges: &[(String, String)],
        seen: &mut Vec<String>,
        out: &mut Vec<Vec<String>>,
    ) {
        if out.len() >= MAX_CHAINS || seen.len() >= MAX_DEPTH {
            return;
        }
        let importers: Vec<&String> = edges
            .iter()
            .filter(|(_, to)| to == node)
            .map(|(from, _)| from)
            .filter(|from| !seen.iter().any(|s| s == *from))
            .collect();
        if importers.is_empty() {
            let mut chain = seen.clone();
            chain.reverse();
            out.push(chain);
            return;
        }
        for from in importers {
            seen.push(from.clone());
            back(from, edges, seen, out);
            seen.pop();
        }
    }
    let mut seen = vec![target.to_string()];
    back(target, edges, &mut seen, &mut out);
    // A target nothing imports yields the one-element chain of itself.
    out.retain(|c| c.len() > 1);
    out
}

/// Every claim the generator imports of the `.vyrn` files under `app_dir`
/// make, in path order (`audience::Claim`).
fn project_claims(
    app_dir: &Path,
    opts: &loader::LoadOptions,
) -> Vec<vyrn_frontend::audience::Claim> {
    let claims = |importer: String| {
        let text = std::fs::read_to_string(&importer).ok()?;
        let program = vyrn_frontend::parser::parse_accum(vyrn_frontend::lexer::lex(&text).ok()?).0;
        Some(vyrn_frontend::audience::claims(&importer, &program, opts))
    };
    files_under(app_dir, &["vyrn"])
        .into_iter()
        .filter_map(claims)
        .flatten()
        .collect()
}

/// The view of the generator input `path` (`audience::InputView`), through the
/// first of `claims` that covers it. `None` for a file no claim covers, or a
/// generator module with no view.
fn input_view(
    claims: &[vyrn_frontend::audience::Claim],
    path: &str,
    p: &Project,
) -> Option<vyrn_frontend::audience::InputView> {
    let claim = claims.iter().find(|c| c.covers(path))?;
    vyrn_frontend::audience::input_view(claim, path, &p.opts, &p.resolver, Some(&*engine()))
}

/// One `toolchain:` row: the tool, the path that would be used, its version,
/// and why that path was chosen.
type ToolRow = (String, String, String, String);

/// A row for a tool resolved by one of `vyrn-codegen`'s `*_from` resolvers.
///
/// The version is the pin for a pinned tool and `unknown` otherwise: running
/// each tool to ask would spend a spawn per row.
fn tool_row(
    name: &str,
    found: Result<Option<(std::path::PathBuf, &'static str)>, String>,
    pin: Option<&str>,
    consulted: &str,
) -> ToolRow {
    let unknown = || vyrn_codegen::toolchain::UNKNOWN_VERSION.to_string();
    match found {
        Ok(Some((path, why))) => {
            let version = match why {
                "pinned" => pin
                    .unwrap_or(vyrn_codegen::toolchain::UNKNOWN_VERSION)
                    .into(),
                _ => unknown(),
            };
            (name.into(), show_path(&path), version, why.into())
        }
        Ok(None) => (
            name.into(),
            "not found".into(),
            unknown(),
            format!("not found: {consulted}"),
        ),
        // An unresolvable pin is a refusal everywhere else, so it prints, with
        // the refusal's words on one line.
        Err(e) => (
            name.into(),
            "unresolved".into(),
            pin.unwrap_or(vyrn_codegen::toolchain::UNKNOWN_VERSION)
                .into(),
            format!(
                "pinned, unresolved: {}",
                e.split_whitespace().collect::<Vec<_>>().join(" ")
            ),
        ),
    }
}

/// [`dos_to_slash`], from a `Path`.
fn show_path(p: &Path) -> String {
    dos_to_slash(&p.to_string_lossy())
}

/// The `toolchain:` section of `vyrn deps`: one row per tool, with the path
/// that would be used, its version, and why that path was chosen.
///
/// Nothing here touches the network: a pin resolves through vendor and the
/// content-addressed cache, and an unresolved one prints as unresolved.
fn print_toolchain(start: &Path, pins: &[(String, String)]) {
    let pin = |tool: &str| {
        pins.iter()
            .find(|(n, _)| n == tool)
            .map(|(_, v)| v.to_string())
    };
    let mut rows: Vec<ToolRow> = Vec::new();
    // clang is discovered, never pinned, so its version is a probe.
    rows.push(match vyrn_codegen::toolchain::clang_from() {
        Some((path, version, why)) => ("clang".into(), show_path(&path), version, why.into()),
        None => tool_row("clang", Ok(None), None, "$CLANG, PATH"),
    });
    rows.push(tool_row(
        "wasmtime",
        vyrn_codegen::toolchain::wasmtime_from(start),
        pin("wasmtime").as_deref(),
        "$VYRN_WASMTIME, tools/",
    ));
    // The native route's tools, pinned under the lock file's names (`wabt`
    // ships `wasm2c`). A found wasm2c prints the version its binary reports.
    rows.push(match vyrn_codegen::toolchain::wasm2c_from(start) {
        Ok(Some(t)) => ("wasm2c".into(), show_path(&t.exe), t.version, t.why.into()),
        other => tool_row(
            "wasm2c",
            other.map(|o| o.map(|t| (t.exe, t.why))),
            pin("wabt").as_deref(),
            "$VYRN_WASM2C, tools/",
        ),
    });
    rows.push(tool_row(
        "simde",
        Ok(vyrn_codegen::toolchain::simde_from(start)),
        pin("simde").as_deref(),
        "$VYRN_SIMDE, tools/",
    ));
    rows.push(tool_row(
        "wasm-opt",
        vyrn_codegen::toolchain::wasm_opt_from(start),
        pin("binaryen").as_deref(),
        "$VYRN_WASM_OPT, tools/",
    ));

    // The version column is not padded: a clang version line can run past a
    // hundred characters.
    let width = |col: fn(&ToolRow) -> &String| {
        rows.iter()
            .map(|r| col(r).chars().count())
            .max()
            .unwrap_or(0)
    };
    let (w0, w1) = (width(|r| &r.0), width(|r| &r.1));
    println!("toolchain:");
    for (name, path, version, why) in &rows {
        println!("  {name:w0$}  {path:w1$}  {version}  ({why})");
    }
}

/// `vyrn deps [artifact]`: prints the resolved module graph of every artifact
/// the manifest's artifact map declares (the floor's reader), then the
/// toolchain.
///
/// A lone artifact named `main` prints its graph with no header. A manifest
/// that declares no artifacts is not an error: it prints the toolchain alone.
fn deps(call: &Call) -> Outcome {
    let name = call.arg();
    let p = Project::of(None, call.flags.clone())?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: no vyrn.von found upward from here");
        return Err(ExitCode::FAILURE);
    };
    let dir = PathBuf::from(&manifest.dir);
    let artifacts = manifest.artifacts.as_ref();
    let list: Vec<&vyrn_frontend::artifacts::Artifact> = match (artifacts, name) {
        // By name only; unlike `why --capability`, not by entry path.
        (Some(map), Some(want)) => match map.list.iter().find(|a| a.name == want) {
            Some(a) => vec![a],
            None => {
                let declared: Vec<&str> = map.list.iter().map(|a| a.name.as_str()).collect();
                eprintln!(
                    "error: {}/vyrn.von declares no artifact `{want}` (declared: {})",
                    manifest.dir,
                    declared.join(", ")
                );
                return Err(ExitCode::from(2));
            }
        },
        (Some(map), None) => map.list.iter().collect(),
        (None, Some(want)) => {
            eprintln!(
                "error: {}/vyrn.von declares no artifacts, so it declares no `{want}`",
                manifest.dir
            );
            return Err(ExitCode::from(2));
        }
        (None, None) => Vec::new(),
    };
    if list.is_empty() {
        println!(
            "{}/vyrn.von declares no artifacts, so there is no module graph to report",
            manifest.dir
        );
        print_toolchain(&dir, &manifest.toolchain);
        return Ok(ExitCode::SUCCESS);
    }

    let bare = list.len() == 1 && list[0].name == "main";
    let mut failed = false;
    for (i, artifact) in list.iter().enumerate() {
        if !bare {
            if i > 0 {
                println!();
            }
            println!(
                "artifact `{}` ({}) \u{2014} {}",
                artifact.name,
                artifact.target,
                artifacts.map_or_else(
                    || artifact.entry.clone(),
                    |m| m.display_path(&artifact.entry)
                )
            );
        }
        let graph = read_source(&artifact.entry).and_then(|s| p.graph(&artifact.entry, &s));
        let Ok(graph) = graph else {
            failed = true;
            continue;
        };
        for (module, imports, _) in graph {
            println!("{module}");
            for i in imports {
                println!("  -> {i}");
            }
        }
    }
    print_toolchain(&dir, &manifest.toolchain);
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// The bytes of a file that cost `vyrn fmt` one unit of [`vyrn_frontend::par`]: ten files of
/// 96 KB take 6.4 ms on one thread and 3.8 ms on four (2027-01-01).
const FMT_BYTES: u64 = 10;

/// What `vyrn fmt` finds for one file.
enum Formatting {
    /// The file is none of the formatter's, which the note says.
    Note(String),
    /// The file is formatted, or its project's `skip` names it.
    Same,
    Changed {
        source: String,
        formatted: String,
    },
}

/// The `format` rules of a directory's manifest, and that manifest's directory.
type Styles = QuickMap<PathBuf, Result<(vyrn_frontend::fmt::Style, PathBuf), String>>;

/// Formats the file at `path` by the rules of its project, which `styles` keeps for the next
/// file of the directory. Writes nothing.
fn fmt_file(path: &str, styles: &mut Styles) -> Result<Formatting, String> {
    if !vyrn_frontend::fmt::formats(path) {
        return Ok(Formatting::Note(format!(
            "note: skipping {path}: `vyrn fmt` formats only .vyrn and .von files"
        )));
    }
    let file = std::path::absolute(path).unwrap_or_else(|_| path.into());
    let dir = file.parent().unwrap_or(&file).to_path_buf();
    let style = (styles.entry(dir)).or_insert_with_key(|dir| vyrn_frontend::manifest::style(dir));
    let (style, root) = style.as_ref().map_err(|e| format!("error: {e}"))?;
    if style.skips(&file, root) {
        return Ok(Formatting::Same);
    }
    let source =
        std::fs::read_to_string(path).map_err(|e| format!("error: cannot read {path}: {e}"))?;
    // A file keeps its line endings: the formatter sees LF, and CRLF is
    // re-applied if the source had any. A mixed file becomes all CRLF.
    let uses_crlf = source.contains("\r\n");
    let normalized = source.replace("\r\n", "\n");
    // A lex error or the re-lex invariant: the file stays untouched.
    let formatted = vyrn_frontend::fmt(&normalized, style)
        .map_err(|d| format!("{path}:{}: {}", d.line, d.message))?;
    let formatted = match uses_crlf {
        true => formatted.replace('\n', "\r\n"),
        false => formatted,
    };
    Ok(match formatted == source {
        true => Formatting::Same,
        false => Formatting::Changed { source, formatted },
    })
}

/// `vyrn fmt [file ...] [--check]`: formats each file in place, or with no
/// files the project `main` and its local imports. `--check` writes nothing,
/// lists the files that would change, and exits 1 if any would.
///
/// The input need only lex. A file that does not is reported and left
/// untouched; the others still format, and the exit is non-zero.
fn fmt_cmd(call: &Call) -> Outcome {
    let flags = call.flags.clone();
    // A converter, not a formatter run: it prints and writes nothing.
    if let Some(path) = call.value("--from-json") {
        return from_json_cmd(
            flags,
            path,
            call.value("--as").unwrap_or("Config"),
            call.value("--from").unwrap_or("./config.vyrn"),
        );
    }
    let check = call.has("--check");
    let files = call.pos.clone();

    let mut had_error = false;
    // No files: the project's `main` and its local imports. Remote modules are
    // pinned and generated ones have no file, so neither is formatted. A load
    // that fails formats `main` alone and fails the command.
    let mut targets = files;
    if targets.is_empty() {
        let p = Project::of(None, flags)?;
        if let Some(main) = p.main() {
            targets = match p.graph(&main, &read_source(&main)?) {
                Ok(graph) => graph
                    .into_iter()
                    .filter(|(key, _, gen)| gen.is_none() && !loader::is_remote(key))
                    .map(|(key, _, _)| key)
                    .collect(),
                Err(_) => {
                    had_error = true;
                    vec![dos_to_slash(&main)]
                }
            };
        }
    }
    if targets.is_empty() {
        return Err(call.refuse("no input files, and no vyrn.von with a `main` found"));
    }

    // A file named twice is one file.
    let mut seen = vyrn_frontend::hash::QuickSet::default();
    targets.retain(|t| seen.insert(t.clone()));
    // Each file is read and formatted on its own, and reported in order.
    let done = vyrn_frontend::par::in_parallel(
        &targets,
        |path| std::fs::metadata(path).map_or(0, |m| (m.len() / FMT_BYTES) as usize),
        QuickMap::default,
        |styles, path| fmt_file(path, styles),
    );
    let mut would_change: Vec<&String> = Vec::new();
    let mut written = 0usize;
    for (path, done) in targets.iter().zip(done) {
        let change = match done {
            Ok(change) => change,
            Err(e) => {
                eprintln!("{e}");
                had_error = true;
                continue;
            }
        };
        match change {
            Formatting::Note(note) => eprintln!("{note}"),
            Formatting::Same => {}
            Formatting::Changed { .. } if check => would_change.push(path),
            Formatting::Changed { source, formatted } => {
                let (old, new) = (source.as_bytes(), formatted.as_bytes());
                match vyrn_frontend::manifest::rewrite_whole(Path::new(path), old, new) {
                    Ok(_) => written += 1,
                    Err(e) => {
                        eprintln!("error: {e}");
                        had_error = true;
                    }
                }
            }
        }
    }

    if check {
        for f in &would_change {
            println!("{f}");
        }
        if !would_change.is_empty() || had_error {
            return Err(ExitCode::FAILURE);
        }
        return Ok(ExitCode::SUCCESS);
    }
    if written > 0 {
        println!(
            "formatted {written} file{}",
            if written == 1 { "" } else { "s" }
        );
    } else if !had_error {
        println!("already formatted");
    }
    Ok(if had_error {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// The converter `vyrn fmt --from-json` runs, written in Vyrn so there is one
/// JSON reader and one VON writer.
///
/// `put` drops the text's final newline because `print` adds one; the output
/// is then exactly what `vyrn fmt` leaves behind.
const FROM_JSON_SRC: &str = r#"import { parseJson } from "std/json/reader"
import { jsonToVon } from "std/von"
import { args } from "std/env"
import { print } from "std/io"
import { panic } from "std/assert"

fn convert(src: String, name: String, module: String) -> Result<String, String> {
    let j = parseJson(src)?
    return jsonToVon(j, name, module)
}

fn put(s: String) -> Int64 {
    print(s.substring(0, s.byteLength - 1))
    return 0
}

fn main() -> Int64 {
    let a = args()
    return match convert(a[0], a[1], a[2]) {
        Ok(text) => put(text),
        Err(e) => panic(e),
    }
}
"#;

/// `vyrn fmt --from-json <file.json> [--as <Type>] [--from <module>]`: prints a
/// JSON file as VON, headed by an `import type` line. Every nested object
/// arrives as a `Map`. Nothing is written to disk.
fn from_json_cmd(flags: GlobalFlags, path: &str, type_name: &str, module: &str) -> Outcome {
    let json = read_source(path)?;
    // A key beside the input file, so `std/` resolves as it would there. No
    // file is read at it.
    let norm = dos_to_slash(path);
    let key = match norm.rfind('/') {
        Some(i) => format!("{}/from-json.vyrn", &norm[..i]),
        None => "from-json.vyrn".to_string(),
    };
    let p = Project::of(Some(&key), flags)?;
    let (program, world) = p.checked(&key, FROM_JSON_SRC)?;
    // Stderr is captured because the wording below rewrites it.
    let bytes = failed(p.compile(&key, &program, world))?;
    let run = wasmrun::Run {
        argv: vec![key.clone(), json, type_name.to_string(), module.to_string()],
        capture_stderr: true,
        capture_stdout: true,
        ..Default::default()
    };
    let out = failed(wasmrun::run(&bytes, run))?;
    if out.code == 0 {
        // The writer knows no line width, and the project may have rules of its own.
        let von = String::from_utf8_lossy(&out.stdout);
        let file = std::path::absolute(path).unwrap_or_else(|_| path.into());
        let (style, _) = failed(vyrn_frontend::manifest::style(
            file.parent().unwrap_or(&file),
        ))?;
        match vyrn_frontend::fmt(&von, &style) {
            Ok(text) => print!("{text}"),
            Err(_) => print!("{von}"),
        }
        return Ok(ExitCode::SUCCESS);
    }
    // The trap names a position in the converter, which the user cannot open;
    // the input file's name replaces it.
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let msg = vyrn_frontend::trap::split(&text)
        .1
        .unwrap_or(text.trim_end());
    let msg = msg
        .split_once(" (from-json.vyrn:")
        .map(|(m, _)| m)
        .unwrap_or(msg);
    eprintln!("error: {path}: {msg}");
    Ok(ExitCode::from((out.code & 0xff) as u8))
}

/// A module to document. `name` (`std/json`, `routes/home`) is the page heading
/// and, with `.md`, the output path.
struct DocModule {
    name: String,
    source: String,
}

/// `vyrn doc [file|dir] [-o <dir>] [--std] [--verify]`: writes Markdown API
/// docs, one `.md` per module plus `index.md`, with `///` blocks verbatim.
/// Output is byte-stable: every list sorted, LF newlines.
///
/// `--verify` writes nothing and exits 1 if the output directory differs from
/// what would be generated.
fn doc_cmd(call: &Call) -> Outcome {
    let out_dir = call.value("-o").unwrap_or("docs/api");
    let modules = discover_doc_modules(call, call.arg(), call.has("--std"))?;
    if modules.is_empty() {
        eprintln!("error: no modules to document");
        return Err(ExitCode::from(2));
    }

    let mut files: Vec<(String, String)> = Vec::new();
    files.push((DOC_INDEX.to_string(), render_doc_index(&modules)));
    for m in &modules {
        let doc = vyrn_frontend::module_doc(&m.source);
        files.push((page_of(&m.name), render_doc_page(&m.name, &doc)));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    Ok(if call.has("--verify") {
        verify_doc_dir(out_dir, &files)
    } else {
        write_doc_dir(out_dir, &files)
    })
}

/// The modules to document:
/// - a file: its local-import closure (`--std` adds the std modules it reaches);
/// - a directory: every `.vyrn` under it, named relative to it;
/// - nothing, with a manifest `main`: that file's closure;
/// - nothing, with `--std`: the whole std library.
fn discover_doc_modules(
    call: &Call,
    target: Option<&str>,
    with_std: bool,
) -> Result<Vec<DocModule>, ExitCode> {
    if let Some(dir) = target.filter(|t| Path::new(t).is_dir()) {
        return scan_doc_dir(dir, "");
    }
    let p = Project::of(target, call.flags.clone())?;
    if let Some(root) = target.map(str::to_string).or_else(|| p.main()) {
        return closure_doc_modules(&p, &root, with_std);
    }
    if !with_std {
        return Err(call.refuse("no input file or directory, and no vyrn.von with a `main` found"));
    }
    match std_root() {
        Some(root) => scan_doc_dir(&root, "std/"),
        None => {
            eprintln!("error: --std given but no std library found (set VYRN_STD)");
            Err(ExitCode::FAILURE)
        }
    }
}

/// Every `.vyrn` file under `dir`, named `<prefix>` plus its path relative to
/// `dir` without the extension. Sorted by name.
fn scan_doc_dir(dir: &str, prefix: &str) -> Result<Vec<DocModule>, ExitCode> {
    let base = dos_to_slash(dir);
    let mut out = Vec::new();
    for p in files_under(Path::new(dir), &["vyrn"]) {
        let rel = rel_name(&p, &base);
        let source = match std::fs::read_to_string(&p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: cannot read {p}: {e}");
                return Err(ExitCode::FAILURE);
            }
        };
        let name = format!("{prefix}{rel}");
        if !prefix.is_empty() && !vyrn_frontend::loader::documented(&name, &source) {
            continue;
        }
        out.push(DocModule { name, source });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// Every local module `root_file` reaches, named relative to the project.
/// `with_std` adds the std modules reached, as `std/<rel>`. Remote and
/// generated modules are never documented.
fn closure_doc_modules(
    p: &Project,
    root_file: &str,
    with_std: bool,
) -> Result<Vec<DocModule>, ExitCode> {
    let source = read_source(root_file)?;
    let root_key = dos_to_slash(root_file);
    let std_root = p.opts.std_root.as_deref().map(dos_to_slash);
    // Local module names are relative to the manifest's directory, else the
    // root file's.
    let base = match &p.manifest {
        Some(m) => m.dir.clone(),
        None => root_key
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default(),
    };
    let graph = p.graph(&root_key, &source)?;

    let mut seen = vyrn_frontend::hash::QuickSet::default();
    let mut out = Vec::new();
    for (key, _imports, gen_source) in graph {
        if gen_source.is_some() || vyrn_frontend::loader::is_remote(&key) {
            continue; // generated + remote modules are out of scope
        }
        let is_std = std_root
            .as_deref()
            .is_some_and(|r| key.starts_with(&format!("{r}/")));
        let name = if is_std {
            if !with_std {
                continue;
            }
            format!("std/{}", rel_name(&key, std_root.as_deref().unwrap_or("")))
        } else {
            rel_name(&key, &base)
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let source = match std::fs::read_to_string(&key) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: cannot read {key}: {e}");
                return Err(ExitCode::FAILURE);
            }
        };
        out.push(DocModule { name, source });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// The module name: `path` relative to `base`, without `.vyrn`. The file stem
/// when `path` is not under `base`.
fn rel_name(path: &str, base: &str) -> String {
    let path = dos_to_slash(path);
    let stripped = if base.is_empty() {
        path.as_str()
    } else {
        path.strip_prefix(&format!("{}/", base.trim_end_matches('/')))
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path))
    };
    stripped
        .strip_suffix(".vyrn")
        .unwrap_or(stripped)
        .to_string()
}

/// Renders `index.md`: each module links to its page, with the first line of
/// its header doc.
fn render_doc_index(modules: &[DocModule]) -> String {
    let mut lines = vec![DOC_TITLE.to_string(), String::new()];
    for m in modules {
        let doc = vyrn_frontend::module_doc(&m.source);
        let summary = doc
            .header_doc
            .as_deref()
            .and_then(|h| h.lines().next())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match summary {
            Some(s) => lines.push(format!("- [{}]({}) \u{2014} {s}", m.name, page_of(&m.name))),
            None => lines.push(format!("- [{}]({})", m.name, page_of(&m.name))),
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// Renders one module page: the header doc, then per export a `##` heading, the
/// signature and its doc, and a `###` section per documented protocol method.
fn render_doc_page(name: &str, doc: &vyrn_frontend::ModuleDoc) -> String {
    // A doc link to an export reaches its `## name` heading, whose anchor
    // GitHub spells in lower case.
    let links = |d: &str| {
        vyrn_frontend::doc_links(d, |n| {
            doc.exports
                .iter()
                .any(|e| e.name == n)
                .then(|| format!("[`{n}`](#{})", n.to_lowercase()))
        })
    };
    let mut blocks: Vec<String> = vec![format!("# {name}")];
    if let Some(h) = &doc.header_doc {
        blocks.push(links(h));
    }
    if doc.exports.is_empty() {
        blocks.push("_No exported declarations._".to_string());
    }
    for e in &doc.exports {
        let mut parts = vec![
            format!("## {}", e.name),
            format!("```vyrn\n{}\n```", e.signature),
        ];
        if let Some(d) = &e.doc {
            parts.push(links(d));
        }
        for (sig, d) in &e.members {
            parts.push(format!("### `{sig}`"));
            parts.extend((!d.is_empty()).then(|| links(d)));
        }
        blocks.push(parts.join("\n\n"));
    }
    let mut page = blocks.join("\n\n");
    page.push('\n');
    page
}

/// Writes `files` under `out_dir`. The index there lists the pages an earlier run
/// wrote: of those, the ones no module has any more are deleted. A file it does not
/// list is somebody's own, so the run leaves it, and stops before it writes anything
/// where a page would replace one.
fn write_doc_dir(out_dir: &str, files: &[(String, String)]) -> ExitCode {
    let out = Path::new(out_dir);
    let index = std::fs::read_to_string(out.join(DOC_INDEX)).unwrap_or_default();
    let written = pages_listed(&index);
    for (rel, content) in files {
        let ours = written.contains(rel) || rel == DOC_INDEX && is_doc_index(&index);
        if !ours && std::fs::read(out.join(rel)).is_ok_and(|old| old != content.as_bytes()) {
            eprintln!(
                "error: {out_dir}/{rel} is not a page `vyrn doc` wrote, and this run would replace it: move it, or write the docs elsewhere with `-o <dir>`"
            );
            return ExitCode::FAILURE;
        }
    }
    let stale = (written.iter()).filter(|page| files.iter().all(|(rel, _)| rel != *page));
    let removed = (stale.filter(|page| std::fs::remove_file(out.join(page)).is_ok())).count();
    for (rel, content) in files {
        let path = out.join(rel);
        if let Some(dir) = path.parent() {
            if let Err(e) = std::fs::create_dir_all(dir) {
                eprintln!("error: cannot create {}: {e}", dir.display());
                return ExitCode::FAILURE;
            }
        }
        if let Err(e) = std::fs::write(&path, content) {
            eprintln!("error: cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    }
    let counted = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let removed = match removed {
        0 => String::new(),
        n => format!(", removed {} of no module", counted(n, "page")),
    };
    println!(
        "wrote {} to {out_dir}{removed}",
        counted(files.len(), "file")
    );
    ExitCode::SUCCESS
}

const DOC_INDEX: &str = "index.md";
const DOC_TITLE: &str = "# API Reference";

fn is_doc_index(text: &str) -> bool {
    text.lines().next() == Some(DOC_TITLE)
}

/// The pages `index`, an `index.md` of `vyrn doc`, lists. A page is only ever a path
/// under the output directory, so a line that leaves it is none.
fn pages_listed(index: &str) -> Vec<String> {
    if !is_doc_index(index) {
        return Vec::new();
    }
    let page = |line: &str| {
        let (_, rest) = line.strip_prefix("- [")?.split_once("](")?;
        let (page, _) = rest.split_once(".md)")?;
        let inside = (Path::new(page).components()).all(|c| matches!(c, Component::Normal(_)));
        inside.then(|| format!("{page}.md"))
    };
    index.lines().filter_map(page).collect()
}

/// The page of the module `name`, a path under the output directory: a `..` of a module
/// outside the project becomes `_up`, and a module named as the index is gets another name.
fn page_of(name: &str) -> String {
    let parts = Path::new(name).components().filter_map(|c| match c {
        Component::Normal(part) => Some(part.to_string_lossy()),
        Component::ParentDir => Some("_up".into()),
        _ => None,
    });
    match parts.collect::<Vec<_>>().join("/") {
        page if page == "index" => "_index.md".to_string(),
        page => format!("{page}.md"),
    }
}

/// `--verify`: exit 1 if `out_dir`'s `.md` files differ from `files` (missing,
/// extra, or content).
fn verify_doc_dir(out_dir: &str, files: &[(String, String)]) -> ExitCode {
    let wanted: vyrn_frontend::hash::QuickSet<String> =
        files.iter().map(|(p, _)| p.clone()).collect();
    let existing: vyrn_frontend::hash::QuickSet<String> =
        existing_md_files(out_dir).into_iter().collect();
    let mut extra: Vec<String> = existing.difference(&wanted).cloned().collect();
    extra.sort();
    if let Some(f) = extra.first() {
        eprintln!(
            "doc drift: {out_dir}/{f} is no page of these modules \u{2014} run `vyrn doc` to update, and move the file if it is your own"
        );
        return ExitCode::FAILURE;
    }
    for (rel, content) in files {
        let path = Path::new(out_dir).join(rel);
        match std::fs::read_to_string(&path) {
            // LF, so a CRLF checkout of a generated doc is not drift.
            Ok(on_disk) if on_disk.replace("\r\n", "\n") == *content => {}
            Ok(_) => {
                eprintln!(
                    "doc drift: {out_dir}/{rel} is out of date \u{2014} run `vyrn doc` to update"
                );
                return ExitCode::FAILURE;
            }
            Err(_) => {
                eprintln!(
                    "doc drift: {out_dir}/{rel} is missing \u{2014} run `vyrn doc` to update"
                );
                return ExitCode::FAILURE;
            }
        }
    }
    println!("docs up to date ({} files)", files.len());
    ExitCode::SUCCESS
}

/// Every `.md` file under `dir`, as `/`-separated paths relative to `dir`.
fn existing_md_files(dir: &str) -> Vec<String> {
    let base = format!("{}/", dos_to_slash(dir).trim_end_matches('/'));
    files_under(Path::new(dir), &["md"])
        .into_iter()
        .map(|f| f.strip_prefix(&base).map_or(f.clone(), str::to_string))
        .collect()
}

/// `vyrn fix [file]`: applies the `.copy()` a diagnostic carries as a [`Fix`] and reports every other diagnostic in the file, because
/// `consume` and `for x in consume xs` are decisions, not edits.
///
/// It edits only the file given; a diagnostic in an import is reported. A round
/// is kept only if the diagnostic count falls, so the file never compiles worse
/// than it did.
fn fix_cmd(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let source = read_source(&path)?;
    let root_key = dos_to_slash(&path);
    let mut text = source.to_string();
    let mut rounds = 0usize;
    let mut applied: Vec<String> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let note = |refused: &mut Vec<String>, n: String| {
        if !refused.contains(&n) {
            refused.push(n);
        }
    };

    loop {
        let diags = fix_diagnostics(&p, &root_key, &text);
        let mut edits: Vec<Fix> = Vec::new();
        let mut elsewhere: Vec<String> = Vec::new();
        for d in &diags {
            let first = d.message.lines().next().unwrap_or_default();
            match (&d.file, d.fixes.as_slice()) {
                (Some(_), _) => {
                    let f = d.shown_file(&root_key, p.opts.std_root.as_deref());
                    elsewhere.push(format!("{f}:{}: {first} (another file)", d.line))
                }
                (None, []) => note(&mut refused, format!("{root_key}:{}: {first}", d.line)),
                (None, fixes) => edits.extend_from_slice(fixes),
            }
        }
        if edits.is_empty() {
            for n in elsewhere {
                note(&mut refused, n);
            }
            break;
        }
        edits.sort_unstable_by_key(|f| f.edit());
        edits.dedup();
        let next = match apply_edits(&text, &edits) {
            Ok(t) => t,
            Err(why) => {
                note(&mut refused, format!("{root_key}: {why}"));
                break;
            }
        };
        // A round that does not reduce the count is discarded whole.
        if fix_diagnostics(&p, &root_key, &next).len() >= diags.len() {
            refused.push(format!(
                "{root_key}: {} edit(s) rolled back \u{2014} they did not reduce the diagnostics",
                edits.len()
            ));
            break;
        }
        text = next;
        applied.extend(edits.iter().map(|f| {
            let (line, col, del, _) = f.edit();
            let what = if del == 0 {
                "`.copy()` inserted"
            } else {
                "`consume` removed"
            };
            format!("{root_key}:{line}:{col}: {what}")
        }));
        rounds += 1;
        // Every round reduces the count; the bound stops a file with hundreds
        // of sites, which can run again.
        if rounds >= 100 {
            break;
        }
    }

    p.save_lock()?;
    if text != source {
        let written = vyrn_frontend::manifest::rewrite_whole(
            Path::new(&path),
            source.as_bytes(),
            text.as_bytes(),
        );
        if let Err(e) = written {
            eprintln!("error: {e}");
            return Err(ExitCode::FAILURE);
        }
    }
    for a in &applied {
        println!("{a}");
    }
    for r in &refused {
        println!("not fixed: {r}");
    }
    println!("{} fix(es) applied, {} left", applied.len(), refused.len());
    // Not a gate: `vyrn check` is.
    Ok(ExitCode::SUCCESS)
}

/// Loads `text` as `root_key` and returns every diagnostic, printing nothing.
/// The checker's and the kernel's ownership refusals arrive as one list.
fn fix_diagnostics(p: &Project, root_key: &str, text: &str) -> Vec<Diagnostic> {
    match vyrn_lower::load_warned(text, root_key, &p.opts, &p.resolver, Some(&*engine())).0 {
        Ok(_) => Vec::new(),
        Err(d) => d,
    }
}

/// Applies each of `at`, sorted ascending by position and distinct, a column
/// counting characters. The edits run from the end, so none moves another's
/// position.
fn apply_edits(text: &str, at: &[Fix]) -> Result<String, String> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let mut out = text.to_string();
    for f in at.iter().rev() {
        let (line, col, del, with) = f.edit();
        let start = *starts
            .get(line.wrapping_sub(1))
            .ok_or_else(|| format!("no line {line}"))?;
        let end = starts.get(line).map_or(text.len(), |e| e - 1);
        let l = &text[start..end];
        // The byte offset of the character `n` places in, `l.len()` for one past the end.
        let offset = |n: usize| {
            let mut at = l.char_indices().map(|(i, _)| i).chain([l.len()]);
            at.nth(n)
                .ok_or_else(|| format!("line {line} has no column {}", n + 1))
        };
        let from = offset(col.wrapping_sub(1))?;
        let to = offset(col.wrapping_sub(1) + del)?;
        out.replace_range(start + from..start + to, with);
    }
    Ok(out)
}

/// A checked program and the World its check judged.
type Loaded = (
    vyrn_frontend::ast::Program,
    std::sync::Arc<vyrn_lower::World>,
);

/// Prints `file:line:col: message` per diagnostic, the file defaulting to
/// `root_key` and a std file named under `opts.std_root`, with its note below,
/// and returns what it printed. `marker` is `""` for an error and
/// `"warning: "` for a warning.
fn print_diagnostics(
    diags: &[Diagnostic],
    root_key: &str,
    opts: &loader::LoadOptions,
    marker: &str,
) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for d in diags {
        let file = d.shown_file(root_key, opts.std_root.as_deref());
        let _ = writeln!(
            text,
            "{}:{}:{}: {}{}",
            file, d.line, d.col, marker, d.message
        );
        if let Some(note) = &d.note {
            let _ = writeln!(text, "  note: {note}");
        }
    }
    // A message may quote a file, and a terminal obeys the control characters in it.
    let plain = |c: char| !c.is_control() || matches!(c, '\n' | '\t');
    if !text.chars().all(plain) {
        let shown = |c: char| match plain(c) {
            true => c.to_string(),
            false => c.escape_unicode().to_string(),
        };
        text = text.chars().map(shown).collect();
    }
    eprint!("{text}");
    text
}

/// One diagnostic as `check --json` prints it: the fields of its printed line, its
/// end column, the name of its rule in `docs/refusals.md`, each way out in words, and
/// the edits a program can apply.
fn diagnostic_json(d: &Diagnostic, root_key: &str, opts: &loader::LoadOptions) -> String {
    let severity = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let (message, ways) = d.sentence_and_ways();
    let ways: Vec<String> = ways.into_iter().map(json_str).collect();
    let or_null = |s: Option<&str>| s.map_or_else(|| "null".to_string(), json_str);
    let edits: Vec<String> = (d.fixes.iter())
        .map(|f| {
            let (line, col, delete, insert) = f.edit();
            let insert = json_str(insert);
            format!(r#"{{"line": {line}, "col": {col}, "delete": {delete}, "insert": {insert}}}"#)
        })
        .collect();
    format!(
        r#"{{"file": {}, "line": {}, "col": {}, "endCol": {}, "severity": "{severity}", "rule": {}, "message": {}, "fixes": [{}], "note": {}, "edits": [{}]}}"#,
        json_str(&d.shown_file(root_key, opts.std_root.as_deref())),
        d.line,
        d.col,
        d.end_col,
        or_null(d.rule.as_ref().map(|r| r.name())),
        json_str(message),
        ways.join(", "),
        or_null(d.note.as_deref()),
        edits.join(", ")
    )
}

/// What a failure the page cannot be told in full says there: its own lines
/// went to stderr where they arose.
const SEE_TERMINAL: &str = "error: the build failed; the terminal shows why\n";

/// `vyrn add <specifier> [--name alias]`: fetches and pins a remote module and
/// records it in vyrn.von's dependencies.
fn add(call: &Call) -> Outcome {
    let spec = call.arg().unwrap_or_default();
    let spec = if spec.ends_with(".vyrn") || spec.ends_with(".json") {
        spec.to_string()
    } else {
        format!("{spec}.vyrn")
    };
    if !vyrn_frontend::loader::is_remote(&spec) {
        eprintln!("error: `add` takes a remote specifier (github:/gist:/https:)");
        return Err(ExitCode::FAILURE);
    }
    let alias = match call.value("--name") {
        Some(a) => a.to_string(),
        None => Path::new(&spec)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "dep".to_string()),
    };

    let p = Project::of(None, call.flags.clone())?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: no vyrn.von found \u{2014} run `vyrn new` or create one first");
        return Err(ExitCode::FAILURE);
    };

    // Fetch here, so a typo fails at once and the next build can run offline.
    failed(vyrn_frontend::loader::ModuleResolver::read(
        &p.resolver,
        &spec,
    ))?;
    p.save_lock()?;

    // Adds to the file as it is under the project lock, so an edit made since the read above
    // survives, and so does all that the file holds.
    let dir = Path::new(&manifest.dir);
    let manifest_path = dir.join("vyrn.von");
    let _held = failed(vyrn_frontend::manifest::lock_project_files(dir))?;
    let text = read_source(&manifest_path.to_string_lossy())?;
    let Some(text) = vyrn_frontend::document::with_entry(&text, "dependencies", &alias, &spec)
    else {
        eprintln!(
            "error: {} holds no `Project {{ .. }}`",
            manifest_path.display()
        );
        return Err(ExitCode::FAILURE);
    };
    if let Err(e) = vyrn_frontend::manifest::write_whole(&manifest_path, text.as_bytes()) {
        eprintln!("error: cannot write {}: {e}", manifest_path.display());
        return Err(ExitCode::FAILURE);
    }
    println!("added `{alias}` -> {spec}");
    Ok(ExitCode::SUCCESS)
}

/// Fetches every platform's published artifact of one pinned tool into the
/// cache and records each in the lock as `tool:<name>@<version>/<platform>`.
///
/// Every platform, so a networked machine records the hashes for one that is
/// not. A platform with no upstream artifact is reported and skipped.
fn update_tool(
    name: &str,
    version: &str,
    lock: &mut remote::Lock,
    offline: bool,
) -> Result<(), String> {
    use vyrn_frontend::toolpin;
    // Before the retain below drops the old pins.
    if offline {
        return Err(format!(
            "{name} {version} must be fetched from the network, and --offline / \
             VYRN_OFFLINE forbids it"
        ));
    }
    // Drop every version's lines, or `vyrn vendor` keeps copying stale pins.
    lock.entries
        .retain(|k, _| !k.starts_with(&format!("tool:{name}@")));
    lock.dirty = true;
    let mut pinned = 0;
    for platform in toolpin::tool_platforms(name) {
        let url = toolpin::tool_url(name, version, platform)?;
        println!("fetching {name} {version} for {platform}");
        let bytes = match remote::fetch(&url) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("  no artifact for {platform}: {e}");
                continue;
            }
        };
        let sha = remote::sha256_hex(&bytes);
        remote::write_blob(&remote::cache_dir(), &sha, &bytes)?;
        lock.entries.insert(
            toolpin::tool_spec(name, version, platform),
            (url, sha.clone()),
        );
        println!("  pinned {platform} {sha}");
        pinned += 1;
    }
    if pinned == 0 {
        return Err(format!(
            "{name} {version} has no published artifact for any of {} \u{2014} check the version",
            toolpin::tool_platforms(name).join(", ")
        ));
    }
    Ok(())
}

/// Fetches the packages `manifest` takes libraries from and this machine does not hold, and
/// saves their pins. Whether there was one.
fn fetched_packages(manifest: Option<&Manifest>, offline: bool) -> Result<bool, String> {
    let Some(m) = manifest else { return Ok(false) };
    let missing: std::collections::BTreeSet<&str> = (m.libraries.iter())
        .filter_map(|l| l.package.as_ref())
        .filter(|p| !p.held)
        .map(|p| p.spec.as_str())
        .collect();
    if missing.is_empty() {
        return Ok(false);
    }
    let mut lock = remote::Lock::in_project(&m.dir)?;
    for spec in missing {
        remote::fetch_package(spec, &mut lock, offline)?;
    }
    if lock.dirty {
        lock.save()?;
    }
    Ok(true)
}

/// `vyrn update --locked` for one tool: makes this machine hold what the lock
/// pins for its platform, and never rewrites the lock.
///
/// The URL and the hash come from the lock; a mismatch is
/// [`remote::upstream_changed`]. CI calls this, because the resolver never
/// reaches the network.
fn verify_tool(
    name: &str,
    version: &str,
    lock: &remote::Lock,
    project_dir: Option<&str>,
    offline: bool,
) -> Result<(), String> {
    use vyrn_frontend::toolpin;
    let platform = if toolpin::tool_platforms(name) == ["any"] {
        "any".to_string()
    } else {
        toolpin::host_platform()
    };
    let spec = toolpin::tool_spec(name, version, &platform);
    // The resolver first: bytes already cached, vendored or unpacked need no
    // network, and this is the path the build takes.
    if let Ok(dir) = toolpin::pinned_tool(project_dir, lock, name, version) {
        println!("{spec} -> {}", dir.display());
        return Ok(());
    }
    let Some((url, sha)) = lock.entries.get(&spec).cloned() else {
        // The resolver's refusal names the platforms the lock covers.
        return toolpin::pinned_tool(project_dir, lock, name, version).map(|_| ());
    };
    if offline {
        // The resolver's refusal for a locked miss.
        return Err(format!(
            "`{spec}` is locked (sha256 {sha}) but not cached, and this is an \
             offline build \u{2014} run once online, `vyrn vendor`, or drop any copy \
             of the file with that hash into the cache"
        ));
    }
    println!("fetching {name} {version} for {platform}");
    let bytes = remote::fetch(&url)?;
    let got = remote::sha256_hex(&bytes);
    if got != sha {
        return Err(remote::upstream_changed(
            &spec,
            &url,
            &got,
            &sha,
            &format!("vyrn update {name}"),
        ));
    }
    remote::write_blob(&remote::cache_dir(), &sha, &bytes)?;
    let dir = toolpin::pinned_tool(project_dir, lock, name, version)?;
    println!("  verified {sha}\n  {spec} -> {}", dir.display());
    Ok(())
}

/// `vyrn update [--locked] [alias|tool]`: re-resolves the remote dependencies
/// (or one alias) and re-pins them, and pins every platform of each manifest
/// `toolchain` tool.
///
/// `--locked` re-resolves nothing and never saves the lock: it fetches only
/// what the caches miss, verifies every byte against the lock, and refuses a
/// mismatch.
fn update(call: &Call) -> Outcome {
    let (flags, alias, locked) = (call.flags.clone(), call.arg(), call.has("--locked"));
    let p = Project::of(None, flags.clone())?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: no vyrn.von found");
        return Err(ExitCode::FAILURE);
    };
    let tools: Vec<(String, String)> = manifest
        .toolchain
        .iter()
        .filter(|(name, _)| alias.is_none_or(|a| a == name))
        .cloned()
        .collect();
    let targets: Vec<(String, String)> = manifest
        .dependencies
        .iter()
        .filter(|(name, spec)| {
            vyrn_frontend::loader::is_remote(spec) && alias.is_none_or(|a| a == name)
        })
        .map(|(n, s)| {
            let s = if s.ends_with(".vyrn") || s.ends_with(".json") {
                s.clone()
            } else {
                format!("{s}.vyrn")
            };
            (n.clone(), s)
        })
        .collect();
    // `Project::of` fetched what the lock pins, so a locked run has nothing left to do.
    let packages: Vec<(&str, &str)> = (manifest.libraries.iter())
        .filter(|l| alias.is_none_or(|a| a == l.name))
        .filter_map(|l| Some((l.name.as_str(), l.package.as_ref()?.spec.as_str())))
        .collect();
    if targets.is_empty() && tools.is_empty() && packages.is_empty() {
        // A known tool the manifest does not declare: "nothing to update"
        // would read as "up to date".
        if let Some(a) = alias.filter(|a| vyrn_frontend::toolpin::KNOWN_TOOLS.contains(a)) {
            eprintln!(
                "error: vyrn.von declares no `toolchain.{a}` \u{2014} add it, then run \
                 `vyrn update {a}` to pin it"
            );
            return Err(ExitCode::FAILURE);
        }
        eprintln!("nothing to update");
        return Ok(ExitCode::SUCCESS);
    }
    let dir = Some(manifest.dir.as_str());
    for (name, version) in &tools {
        let mut lock = remote::held(&p.resolver.lock);
        failed(if locked {
            verify_tool(name, version, &lock, dir, flags.offline)
        } else {
            update_tool(name, version, &mut lock, flags.offline)
        })?;
    }
    for (name, spec) in packages.iter().filter(|_| !locked) {
        let mut lock = remote::held(&p.resolver.lock);
        println!("re-resolving `{name}` ({spec})");
        lock.entries.remove(*spec);
        failed(remote::fetch_package(spec, &mut lock, flags.offline))?;
    }
    for (name, spec) in &targets {
        let mut lock = remote::held(&p.resolver.lock);
        // Removing the entry makes a normal run re-resolve it; a locked run
        // reads through the existing pin, which verifies the hash.
        if !locked {
            lock.entries.remove(spec);
            lock.dirty = true;
            println!("re-resolving `{name}` ({spec})");
        } else if !lock.entries.contains_key(spec) {
            // An unpinned spec would reach the resolver and be fetched.
            eprintln!(
                "error: `{name}` ({spec}) is not pinned in vyrn.lock \u{2014} run \
                 `vyrn update {name}` once online to pin it"
            );
            return Err(ExitCode::FAILURE);
        }
    }
    for (_, spec) in &targets {
        failed(vyrn_frontend::loader::ModuleResolver::read(
            &p.resolver,
            spec,
        ))?;
    }
    if !locked {
        p.save_lock()?;
    }
    Ok(ExitCode::SUCCESS)
}

/// `vyrn laws [accept]`: records the laws of the project's `proved` modules
/// in its `vyrn.lock`, or without such a project std's in `std/laws.lock`.
fn laws_cmd(call: &Call) -> Outcome {
    use vyrn_frontend::laws;
    let accept = match call.pos.first().map(String::as_str) {
        None => false,
        Some("accept") => true,
        Some(other) => return Err(call.refuse(&format!("unexpected argument `{other}`"))),
    };
    let manifest = failed(vyrn_frontend::manifest::find(Path::new(".")))?;
    let (book, modules) = match manifest.map(|m| m.proved).filter(|p| !p.is_empty()) {
        Some(proved) => (proved.book(), proved.modules()),
        None => {
            let Some(dir) = vyrn_frontend::manifest::std_root() else {
                eprintln!("error: {}", vyrn_frontend::manifest::std_root_missing());
                return Err(ExitCode::FAILURE);
            };
            let modules = failed(laws::std_modules(Path::new(&dir)))?;
            (laws::Book::std(&dir), modules)
        }
    };
    match laws::record(&book, &modules, accept) {
        Ok(rows) => {
            println!("{}: {rows} functions", book.path);
            Ok(ExitCode::SUCCESS)
        }
        Err(breaks) => {
            breaks.iter().for_each(|b| eprintln!("{b}"));
            Err(ExitCode::FAILURE)
        }
    }
}

/// `vyrn vendor [--check]`: copies every locked blob into the vendor directory,
/// or with `--check` verifies each is there.
fn vendor(call: &Call) -> Outcome {
    let check = call.has("--check");
    let p = Project::of(None, call.flags.clone())?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: no vyrn.von found");
        return Err(ExitCode::FAILURE);
    };
    let lock = remote::held(&p.resolver.lock);
    let vend = remote::vendor_dir(&manifest.dir);
    let cache = remote::cache_dir();
    let mut missing = 0;
    for (spec, (_, sha)) in &lock.entries {
        let vendored = vend.join(sha);
        if vendored.is_file() {
            let ok = std::fs::read(&vendored)
                .map(|b| remote::sha256_hex(&b) == *sha)
                .unwrap_or(false);
            if ok {
                continue;
            }
            eprintln!("corrupt vendor blob for `{spec}` ({sha})");
            missing += 1;
            continue;
        }
        if check {
            eprintln!("missing from vendor: `{spec}` ({sha})");
            missing += 1;
            continue;
        }
        let cached = cache.join(sha);
        match std::fs::read(&cached) {
            Ok(bytes) if remote::sha256_hex(&bytes) == *sha => {
                if let Err(e) = remote::write_blob(&vend, sha, &bytes) {
                    eprintln!("error: cannot vendor `{spec}`: {e}");
                    return Err(ExitCode::FAILURE);
                }
                println!("vendored `{spec}`");
            }
            _ => {
                eprintln!(
                    "cannot vendor `{spec}`: not in the cache \u{2014} run the build once \
                      (online) first"
                );
                missing += 1;
            }
        }
    }
    if missing > 0 {
        eprintln!(
            "{missing} entr{} not vendored",
            if missing == 1 { "y" } else { "ies" }
        );
        return Err(ExitCode::FAILURE);
    }
    println!(
        "vendor is complete ({} entr{})",
        lock.entries.len(),
        if lock.entries.len() == 1 { "y" } else { "ies" }
    );
    Ok(ExitCode::SUCCESS)
}

/// Pretty-prints a Json value with a 4-space indent, keys in their order.
fn json_pretty(j: &vyrn_frontend::schema::Json, depth: usize) -> String {
    use vyrn_frontend::schema::Json;
    let pad = "    ".repeat(depth + 1);
    let close = "    ".repeat(depth);
    match j {
        Json::Null => "null".into(),
        Json::Bool(b) => b.to_string(),
        Json::Num(n) => {
            if n.fract() == 0.0 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        Json::Str(s) => json_str(s),
        Json::Arr(items) => {
            if items.is_empty() {
                return "[]".into();
            }
            let inner: Vec<String> = items
                .iter()
                .map(|v| format!("{pad}{}", json_pretty(v, depth + 1)))
                .collect();
            format!("[\n{}\n{close}]", inner.join(",\n"))
        }
        Json::Obj(fields) => {
            if fields.is_empty() {
                return "{}".into();
            }
            let inner: Vec<String> = fields
                .iter()
                .map(|(k, v)| format!("{pad}{}: {}", json_str(k), json_pretty(v, depth + 1)))
                .collect();
            format!("{{\n{}\n{close}}}", inner.join(",\n"))
        }
    }
}

/// `vyrn bench`: runs the root file's `bench` blocks in declaration order.
///
/// - default: times each body in a native harness ([`bench_native`]) and
///   prints min, median and mean per iteration.
/// - `--check`: runs each body once, compiled, with no timing; exit 1 if any
///   trapped.
/// - `--json`: the machine-readable report.
/// - `--compare <baseline.json>`: see [`bench_compare`].
///
/// `--check` excludes `--json` and `--compare`.
fn bench_cmd(call: &Call) -> Outcome {
    let filter = call.value("--name");
    let (check, json, compare) = (
        call.has("--check"),
        call.has("--json"),
        call.value("--compare"),
    );
    let threshold = match call.parsed::<f64>("--threshold", "a positive number")? {
        None => 1.5,
        Some(t) if t > 0.0 => t,
        Some(_) => return Err(call.refuse("--threshold needs a positive number")),
    };
    if check && (json || compare.is_some()) {
        return Err(call.refuse("--check cannot be combined with --json or --compare"));
    }

    let (mut p, path) = call.root()?;
    p.opts.runs = Runs::Native;
    let source = read_source(&path)?;
    let doors = vyrn_frontend::bodies::Doors {
        bench: true,
        named: filter.map(str::to_string),
    };
    let loaded = match check {
        true => p.opened(&path, &source, &doors)?,
        false => p.checked(&path, &source)?,
    };
    if doors.of(&loaded.0).is_empty() {
        println!("no benches");
        return Ok(ExitCode::SUCCESS);
    }

    if check {
        return testrun::check_benches(&p, &path, loaded, &doors);
    }
    if let Some(baseline) = compare {
        let ungate = call.value("--ungate");
        return Ok(bench_compare(
            &p, &path, filter, baseline, threshold, ungate,
        ));
    }
    let (code, _) = bench_native(&p, &path, filter, json, false)?;
    Ok(code)
}

/// Lifts the selected bench bodies to functions, replaces `main` with a
/// `std/test/benchmark` harness, builds it on the native route and runs it. With
/// `capture`, returns the harness's stdout.
fn bench_native(
    p: &Project,
    path: &str,
    filter: Option<&str>,
    json: bool,
    capture: bool,
) -> Result<(ExitCode, Option<String>), ExitCode> {
    use vyrn_frontend::ast::{Block, Expr, Id, Stmt, Type};

    // The harness import is appended, so every original line keeps its number.
    // One load, not two: the loader's name-privacy rename works only across
    // modules it sees in one load, and a merged second load bound `std/test/benchmark`'s
    // private calls to a user function of the same name.
    let source = read_source(path)?;
    let source = format!(
        "{source}
import {{ benchOne }} from \"std/test/benchmark\"
"
    );
    let harness = |opts: &mut loader::LoadOptions| opts.host_calls = &["benchMeasure", "benchJson"];
    let (mut program, _) =
        (p.checked_said(path, &source, harness)).map_err(|_| ExitCode::FAILURE)?;

    let selected: Vec<vyrn_frontend::ast::NamedBlock> = program
        .benches
        .iter()
        .filter(|b| filter.is_none_or(|sub| b.name.contains(sub)))
        .cloned()
        .collect();
    let mut harness_stmts: Vec<Stmt> = Vec::new();
    let mut width = 0i64;
    for b in &selected {
        // The label `bench "<name>"`.
        let w = (b.name.len() + 8) as i64;
        if w > width {
            width = w;
        }
    }
    let mut measure_calls: Vec<Expr> = Vec::new();
    for (slot, b) in selected.iter().enumerate() {
        program.functions.push(vyrn_frontend::bodies::synth_fn(
            format!("__vyrn_bench_body_{slot}"),
            b.body.clone(),
            Type::Unit,
            b.line,
            false,
        ));
        let body_ref = Expr::var(format!("__vyrn_bench_body_{slot}"), 0);
        if json {
            measure_calls.push(Expr::call(
                "benchMeasure",
                vec![Expr::str(b.name.clone()), body_ref],
                0,
            ));
        } else {
            harness_stmts.push(Stmt::expr(Expr::call(
                "benchOne",
                vec![Expr::str(b.name.clone()), Expr::int(width), body_ref],
                0,
            )));
        }
    }
    if json {
        // `print(benchJson([benchMeasure(..), ..], "native", "O2"))`.
        harness_stmts.push(Stmt::expr(Expr::call(
            "print",
            vec![Expr::call(
                "benchJson",
                vec![
                    Expr::ArrayLit {
                        id: Id::NEW,
                        elems: measure_calls,
                        line: 0,
                    },
                    Expr::str("native"),
                    Expr::str("O2"),
                ],
                0,
            )],
            0,
        )));
    } else {
        harness_stmts.push(Stmt::expr(Expr::call("print", vec![Expr::str("")], 0)));
        harness_stmts.push(Stmt::expr(Expr::call(
            "print",
            vec![Expr::str(format!("{} benches", selected.len()))],
            0,
        )));
    }
    harness_stmts.push(Stmt::ret(Expr::int(0), 0));

    program.functions.retain(|f| f.name != "main");
    program.functions.push(vyrn_frontend::bodies::synth_fn(
        "main".to_string(),
        Block {
            id: Id::NEW,
            stmts: harness_stmts,
        },
        Type::Int,
        0,
        false,
    ));
    program.benches.clear();
    program.tests.clear();
    vyrn_frontend::number_again(&mut program);
    // As a test host: the lifted bodies are checked again for the lowering's
    // record, and outside a host `blackBox` is refused, so the core cannot
    // lower the bodies and their locals leak.
    program.host.test = true;

    // The route and target `vyrn build` ships, so the timing describes the
    // artifact.
    let tools = p.tools(path)?;
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("bench");
    let dir = std::env::temp_dir().join(format!(
        "vyrn-bench-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("error: cannot create temp dir {}: {e}", dir.display());
        return Err(ExitCode::FAILURE);
    }
    let exe_name = if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    };
    let out_path = dir.join(&exe_name);
    let world = vyrn_lower::analyze(&program);
    let out = out_path.to_string_lossy();
    let built = build_wasm2c(p, path, &program, world, &out, tools);
    if built.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(ExitCode::FAILURE);
    }
    // `VYRN_BENCH_KEEP` leaves the temp dir (the wasm, the binary) for a
    // debugger: a binary that faults dies before its report line.
    let keep = std::env::var_os("VYRN_BENCH_KEEP").is_some();
    let cleanup = |dir: &std::path::Path| {
        if keep {
            eprintln!("VYRN_BENCH_KEEP: artifacts left in {}", dir.display());
        } else {
            let _ = std::fs::remove_dir_all(dir);
        }
    };
    let (code, out) = if capture {
        match Command::new(&out_path).output() {
            Ok(o) => {
                use std::io::Write;
                let _ = std::io::stderr().write_all(&o.stderr);
                (
                    (o.status.code().unwrap_or(1) & 0xff) as u8,
                    Some(String::from_utf8_lossy(&o.stdout).into_owned()),
                )
            }
            Err(e) => {
                eprintln!(
                    "error: failed to run bench binary ({}): {e}",
                    out_path.display()
                );
                cleanup(&dir);
                return Err(ExitCode::FAILURE);
            }
        }
    } else {
        match Command::new(&out_path).status() {
            Ok(s) => ((s.code().unwrap_or(1) & 0xff) as u8, None),
            Err(e) => {
                eprintln!(
                    "error: failed to run bench binary ({}): {e}",
                    out_path.display()
                );
                cleanup(&dir);
                return Err(ExitCode::FAILURE);
            }
        }
    };
    cleanup(&dir);
    Ok((ExitCode::from(code), out))
}

/// The bench names an ungate file lists: one per line, `#` starts a comment.
fn bench_ungate_list(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| match l.find('#') {
            Some(i) => &l[..i],
            None => l,
        })
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// `(name, minNs)` per bench of a `--json` report or baseline, in order. `None`
/// if `doc` is not `{ benches: [ { name, minNs } ] }`.
fn bench_min_table(doc: &vyrn_frontend::schema::Json) -> Option<Vec<(String, f64)>> {
    use vyrn_frontend::schema::Json;
    let benches = match doc.get("benches") {
        Some(Json::Arr(items)) => items,
        _ => return None,
    };
    let mut out = Vec::new();
    for b in benches {
        let name = match b.get("name") {
            Some(Json::Str(s)) => s.clone(),
            _ => return None,
        };
        let min = match b.get("minNs") {
            Some(Json::Num(n)) => *n,
            _ => return None,
        };
        out.push((name, min));
    }
    Some(out)
}

/// A baseline not yet seeded from CI: `"placeholder": true` or an empty
/// `benches` array. `--compare` then reports every bench `new`.
fn baseline_is_placeholder(doc: &vyrn_frontend::schema::Json) -> bool {
    use vyrn_frontend::schema::Json;
    if let Some(Json::Bool(true)) = doc.get("placeholder") {
        return true;
    }
    matches!(doc.get("benches"), Some(Json::Arr(items)) if items.is_empty())
}

/// `vyrn bench --compare <baseline.json> [--threshold <factor>]`: runs the
/// benches and compares each min against the baseline's, corrected by
/// [`bench_host_scale`]. Only a `Verdict::Regressed` fails the command.
fn bench_compare(
    p: &Project,
    path: &str,
    filter: Option<&str>,
    baseline_path: &str,
    threshold: f64,
    ungate_path: Option<&str>,
) -> ExitCode {
    // The baseline first, so a broken one fails before the slow run.
    let baseline_text = match std::fs::read_to_string(baseline_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error: cannot read baseline {baseline_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let baseline_doc = match vyrn_frontend::schema::parse_json(&baseline_text) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: {baseline_path} is not valid JSON: {e}");
            return ExitCode::from(2);
        }
    };
    let placeholder = baseline_is_placeholder(&baseline_doc);
    let baseline = if placeholder {
        Vec::new()
    } else {
        match bench_min_table(&baseline_doc) {
            Some(t) => t,
            None => {
                eprintln!("error: {baseline_path} is not a bench report (expected `benches: [ {{ name, minNs }} ]`)");
                return ExitCode::from(2);
            }
        }
    };

    let (run_code, captured) = match bench_native(p, path, filter, true, true) {
        Ok(run) => run,
        Err(code) => return code,
    };
    let run_json = match captured {
        Some(j) => j,
        None => return run_code, // the run failed; its error already printed
    };
    let run_doc = match vyrn_frontend::schema::parse_json(&run_json) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error: bench --json output did not parse: {e}");
            return ExitCode::FAILURE;
        }
    };
    let run = match bench_min_table(&run_doc) {
        Some(t) => t,
        None => {
            eprintln!("error: bench --json output was not the expected shape");
            return ExitCode::FAILURE;
        }
    };

    if placeholder {
        eprintln!("note: {baseline_path} is a placeholder baseline \u{2014} every bench reports `new` (refresh it from a CI --json artifact)");
    }

    // Its own file: a reseed replaces `bench/baseline.json` verbatim.
    let ungated = match ungate_path {
        None => Vec::new(),
        Some(p) => match std::fs::read_to_string(p) {
            Ok(t) => bench_ungate_list(&t),
            Err(e) => {
                eprintln!("error: cannot read ungate list {p}: {e}");
                return ExitCode::from(2);
            }
        },
    };

    let scale = bench_host_scale(&run, &baseline);
    if scale != 1.0 {
        println!(
            "host scale x{scale:.3} (median of the matched benches; every factor below is corrected by it)"
        );
    }
    let (verdicts, regressed) = bench_verdicts(&run, &baseline, threshold, &ungated);
    for (name, v) in &verdicts {
        println!("bench {name:?} ... {}", v.render());
    }
    if regressed > 0 {
        println!("\n{regressed} regressed (threshold x{threshold:.2})");
        ExitCode::FAILURE
    } else {
        println!("\nno regressions (threshold x{threshold:.2})");
        ExitCode::SUCCESS
    }
}

/// One bench's comparison outcome. A factor is the host-normalized
/// `min / baselineMin`.
#[derive(Debug, PartialEq)]
enum Verdict {
    Ok,
    /// Slower than `baselineMin * threshold`.
    Regressed(f64),
    /// Over the threshold in a bench the ungate list names; not a regression.
    Ungated(f64),
    /// In the run, absent from the baseline.
    New,
    /// In the baseline, absent from the run.
    MissingFromRun,
}

impl Verdict {
    fn render(&self) -> String {
        match self {
            Verdict::Ok => "ok".to_string(),
            Verdict::Regressed(f) => format!("REGRESSED x{f:.2}"),
            Verdict::Ungated(f) => format!("x{f:.2} \u{2014} not gated on this fleet"),
            Verdict::New => "new".to_string(),
            Verdict::MissingFromRun => "missing-from-run".to_string(),
        }
    }
}

/// How much slower this host is than the baseline's, as the median of every
/// matched bench's `min / baselineMin`.
///
/// CI runners drift 1.2x to 1.35x between CPU generations. A regression moves a
/// few rows and barely moves the median; a slow runner moves every row. Below
/// [`BENCH_SCALE_QUORUM`] matched rows the median would be the regression
/// itself, so the scale is 1.0.
fn bench_host_scale(run: &[(String, f64)], baseline: &[(String, f64)]) -> f64 {
    let mut factors: Vec<f64> = run
        .iter()
        .filter_map(|(name, min)| {
            baseline
                .iter()
                .find(|(n, _)| n == name)
                .filter(|(_, base)| *base > 0.0)
                .map(|(_, base)| min / base)
        })
        .collect();
    if factors.len() < BENCH_SCALE_QUORUM {
        return 1.0;
    }
    factors.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = factors.len() / 2;
    if factors.len() % 2 == 0 {
        (factors[mid - 1] + factors[mid]) / 2.0
    } else {
        factors[mid]
    }
}

/// The matched benches [`bench_host_scale`] needs: enough that one regressed
/// row cannot carry the median, few enough that the corpus's larger files get
/// the correction.
const BENCH_SCALE_QUORUM: usize = 8;

/// Compares each run bench's min against the same-named baseline entry. Returns
/// the verdicts (run benches in order, then baseline-only ones) and the count
/// of regressions. A zero or absent baseline min is `New`.
fn bench_verdicts(
    run: &[(String, f64)],
    baseline: &[(String, f64)],
    threshold: f64,
    ungated: &[String],
) -> (Vec<(String, Verdict)>, usize) {
    let lookup = |name: &str| baseline.iter().find(|(n, _)| n == name).map(|(_, m)| *m);
    let scale = bench_host_scale(run, baseline);
    let mut out = Vec::new();
    let mut regressed = 0usize;
    for (name, min) in run {
        let v = match lookup(name) {
            Some(base) if base > 0.0 => {
                let factor = (min / base) / scale;
                if factor > threshold {
                    if ungated.iter().any(|u| u == name) {
                        Verdict::Ungated(factor)
                    } else {
                        regressed += 1;
                        Verdict::Regressed(factor)
                    }
                } else {
                    Verdict::Ok
                }
            }
            _ => Verdict::New,
        };
        out.push((name.clone(), v));
    }
    for (name, _) in baseline {
        if !run.iter().any(|(n, _)| n == name) {
            out.push((name.clone(), Verdict::MissingFromRun));
        }
    }
    (out, regressed)
}

/// The door `vyrn serve` begins once `main` ran: `std/web/server` on the root's
/// `handle`. The command names the port, so the module's is not read.
const SERVE_DOOR: &str = r#"
import { Listen as VyrnServeListen, serve as vyrnServeOn } from "std/web/server"
export extern fn vyrnServe() -> Int64 {
    return await vyrnServeOn(handle, VyrnServeListen { host: "127.0.0.1", port: 0 })
}
"#;

/// The `main` of a served root that has none: `_start` initializes the module's
/// state.
const SERVE_MAIN: &str = "fn main() -> Int64 {\n    return 0\n}\n";

/// The `main` of a root that has a `handle` and none, in every command but
/// `vyrn serve` and `vyrn dev`: the program is the server.
const SERVER_MAIN: &str = r#"
import { serveArgs as vyrnServeArgs } from "std/web/server"
fn main() -> Int64 {
    return await vyrnServeArgs(handle)
}
"#;

/// `vyrn serve [file] [--port N] [--workers N]`: an HTTP/1.1 host on `std::net`
/// running the file's `handle`, by default on port 8080. See [`serve_loop`].
fn serve_cmd(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let what = call.cmd.name;
    let build = |workers| {
        let source = read_source(&path)?;
        let how = (workers, call.flags.profile);
        serve_build(&p, &path, &source, how, what).map_err(|_| ExitCode::FAILURE)
    };
    serve_loop(call, None, build, |port, n| match n {
        Some(n) => eprintln!("serving {path} on http://localhost:{port} with {n} workers"),
        None => eprintln!("serving {path} on http://localhost:{port}"),
    })
}

/// What a root's `source` declares of a server: whether it has
/// `fn handle(req: Request) -> Response`, spelled exactly, and whether it has a
/// `main`.
fn serves(source: &str) -> (bool, bool) {
    let Ok(tokens) = vyrn_frontend::lexer::lex(source) else {
        return (false, false);
    };
    let (program, _) = vyrn_frontend::parser::parse_accum(tokens);
    let fns = &program.functions;
    (
        fns.iter().any(|f| f.is_served()),
        fns.iter().any(|f| f.name == "main"),
    )
}

/// `source`, with [`SERVER_MAIN`] where it has a `handle` and no `main`.
fn with_server_main(source: String) -> String {
    match serves(&source) {
        (true, false) => source + SERVER_MAIN,
        _ => source,
    }
}

/// A served root, built: its `main` has run once.
enum Served {
    /// The sequential loop's one resident instance.
    One(wasmrun::Resident),
    /// The `--workers` module, the run of each worker's instance, and what `main` left,
    /// which each goes on from.
    Pool(std::sync::Arc<(wasmrun::Compiled, wasmrun::Run, wasmrun::Left)>),
}

/// The run every instance of a served `root` starts with.
fn serve_run(root: &str) -> wasmrun::Run {
    wasmrun::Run {
        argv: vec![root.to_string()],
        ..Default::default()
    }
}

/// Loads `root`'s `source` with the [`SERVE_DOOR`], compiles it and runs its
/// `main` once. `how` is whether `--workers` was given and the instrument of
/// `--profile`, and `what` names the command.
///
/// Without `workers`, `main` runs on the instance that answers every request,
/// so each request sees what `main` wrote. With it, `main` runs on a setup
/// instance that is then dropped, and each worker goes on from a copy of its
/// memory: the state is the same in all, a random initializer's included, and
/// `main`'s effects happen once. It stays the same because
/// [`refuse_workers_if_stateful`] showed that `handle` stores into none.
///
/// # Errors
///
/// The text it printed on stderr: the load's diagnostics or one `error:` line.
fn serve_build(
    p: &Project,
    root: &str,
    source: &str,
    (workers, how): (bool, Option<Instrument>),
    what: &str,
) -> Result<Served, String> {
    let (handle, main) = serves(source);
    if !handle {
        // The load's own errors come first: they may be why.
        p.checked_said(root, source, |_| {})?;
        return Err(said(format!(
            "`vyrn {what}` needs `fn handle(req: Request) -> Response` in {root}"
        )));
    }
    // Appended before the load, so it is checked and every program line keeps
    // its number.
    let main = if main { "" } else { SERVE_MAIN };
    let (program, world) =
        p.checked_said(root, &format!("{source}\n{SERVE_DOOR}{main}"), |_| {})?;
    if workers {
        if let Some(refusal) = refuse_workers_if_stateful(&program, &world) {
            return Err(said(refusal));
        }
    }
    let mut run = serve_run(root);
    if let Some(how) = how {
        let table = cost_table(&program, &world, root, false).0;
        let stamp = stamp_of(p, root, source)?;
        run.sampled = how == Instrument::Time;
        run.record = Some(keep_live(
            &program,
            table,
            root,
            &[format!("vyrn {what}")],
            stamp,
        ));
    }
    let bytes = p.compile(root, &program, world).map_err(said)?;
    let module = wasmrun::compile(&bytes, run.gauge()).map_err(said)?;
    let (res, code) = wasmrun::start_on(&module, &run, None).map_err(said)?;
    if code != 0 {
        return Err(said(format!("main returned {code}, aborting {what}")));
    }
    if !workers {
        return Ok(Served::One(res));
    }
    let left = res.left(&module).map_err(|why| {
        said(format!(
            "`--workers` starts each worker from a copy of the memory `main` leaves, and this \
             program {why} before it serves, which no copy holds \u{2014} run without `--workers`"
        ))
    })?;
    Ok(Served::Pool(std::sync::Arc::new((
        module,
        serve_run(root),
        left,
    ))))
}

/// The one serving path of `vyrn serve` and `vyrn dev`: binds `--port`, builds
/// with `build`, then answers on the port until the process ends.
///
/// `build` gets whether `--workers` was given. A [`Served::One`] answers every
/// request on one instance, so module state needs no locking; a
/// [`Served::Pool`] has one per worker, on one door. `banner` prints once the
/// build is up, given the bound port and the worker count.
///
/// `dev` is `vyrn dev`'s static tree and watcher.
fn serve_loop(
    call: &Call,
    dev: Option<std::sync::Arc<DevAssets>>,
    build: impl FnOnce(bool) -> Result<Served, ExitCode>,
    banner: impl Fn(u16, Option<usize>),
) -> Outcome {
    let port = call
        .parsed("--port", "a number in 0..=65535")?
        .unwrap_or(8080);
    let workers = call.parsed::<std::num::NonZeroUsize>("--workers", "a positive number")?;
    if workers.is_some() && call.flags.profile.is_some() {
        return Err(call.refuse("a profile measures one instance; run without --workers"));
    }
    // Bound before `main` runs, so a port clash fails first.
    let door = std::net::TcpListener::bind(("127.0.0.1", port))
        .and_then(sockets::Door::open)
        .map_err(|e| {
            eprintln!("error: cannot bind port {port}: {e}");
            ExitCode::FAILURE
        })?;
    let served = build(workers.is_some())?;
    // The build that answers; a page it serves names it.
    let gen = dev.as_ref().map_or(0, |d| d.live.first);
    let up = |n| {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        banner(door.port(), n);
    };
    let hosted = |gen: u64| sockets::Hosted {
        door: std::sync::Arc::clone(&door),
        dev: dev.clone().map(|d| {
            let front: std::sync::Arc<sockets::Fronts> =
                std::sync::Arc::new(move |s, method, path| dev_front(&d, s, method, path));
            (reload_script(gen), front)
        }),
    };
    let live = dev.as_deref();
    let pool = match served {
        Served::One(res) => {
            up(None);
            let stopped = serve_instance(res, live, hosted, gen, |gen| {
                match live.and_then(|d| d.live.newer(gen)) {
                    Some(Served::One(next)) => Some(next),
                    _ => None,
                }
            });
            return stopped
                .then_some(ExitCode::SUCCESS)
                .ok_or(ExitCode::FAILURE);
        }
        Served::Pool(pool) => pool,
    };
    // `build` made a pool, so `--workers` was given.
    let n = workers.map_or(1, usize::from);
    let stopped = std::thread::scope(|s| {
        let mut all = Vec::new();
        for i in 0..n {
            let (pool, hosted) = (&pool, &hosted);
            let start = move |(m, run, left): &(_, _, _)| match wasmrun::resume(m, run, left) {
                Ok(res) => Some(res),
                Err(e) => {
                    eprintln!("error: worker {i}: {e}");
                    None
                }
            };
            let worker = std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::RUN_STACK_BYTES)
                .spawn_scoped(s, move || {
                    let Some(res) = start(pool) else { return false };
                    serve_instance(res, live, hosted, gen, |gen| {
                        match live.and_then(|d| d.live.newer(gen)) {
                            Some(Served::Pool(next)) => start(&*next),
                            _ => None,
                        }
                    })
                })
                .expect("failed to spawn a worker thread");
            all.push(worker);
        }
        up(Some(n));
        // Every one is waited for: each answers the requests it has.
        all.into_iter()
            .fold(true, |ok, w| w.join().unwrap_or(false) && ok)
    });
    stopped
        .then_some(ExitCode::SUCCESS)
        .ok_or(ExitCode::FAILURE)
}

/// Runs [`SERVE_DOOR`] on `res`, which `hosted` answers for, until the server
/// ends. Returns whether it was asked to stop: else it could not listen.
///
/// Under `vyrn dev`, `newer` hands the instance of a newer build, which replaces
/// `res` before its next completion; each request `res` has not answered gets a
/// 503, because its task's state does not carry into the new build.
fn serve_instance(
    mut res: wasmrun::Resident,
    dev: Option<&DevAssets>,
    hosted: impl Fn(u64) -> sockets::Hosted,
    mut gen: u64,
    mut newer: impl FnMut(&mut u64) -> Option<wasmrun::Resident>,
) -> bool {
    loop {
        res.host(hosted(gen));
        if let Some(d) = dev {
            d.live.ring(res.bell());
        }
        let door = match res.begin("vyrnServe", &[]) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("error: {e}");
                return false;
            }
        };
        let next = loop {
            if let Some(next) = newer(&mut gen) {
                break next;
            }
            if let Err(e) = res.wake_next() {
                eprintln!("error: {e}");
            }
            for (id, end) in res.ended() {
                let stopped = matches!(end, Ok(Some(wasmtime::Val::I64(0))));
                if let Err(e) = end {
                    // The module said why, unless the engine ended it.
                    if let Some(said) = wasmrun::engine_trap(&e) {
                        eprintln!("error: {said}");
                    }
                }
                if id == door {
                    return stopped;
                }
            }
        };
        res.replaced();
        res = next;
    }
}

/// The `--workers` gate: `handle` must store into no module state, transitively,
/// by the effect judgment. State it only reads is the same in every worker ([`wasmrun::resume`]).
/// Returns the refusal with
/// the call path, or `None` when workers are sound. Other effects (`print`,
/// file I/O) are allowed: each output line stays atomic.
fn refuse_workers_if_stateful(
    program: &vyrn_frontend::ast::Program,
    world: &vyrn_lower::World,
) -> Option<String> {
    // The loader renames the root's `handle` apart when an import declares one.
    let handle = (program.functions.iter()).find(|f| {
        f.module.is_none() && program.spellings.written(&f.name) == vyrn_frontend::ast::SERVED
    })?;
    let (path, global) = world.state_path(world.fn_id(&handle.name)?)?;
    let rows = world.fn_rows();
    let written = |n: &str| program.spellings.written(n).to_string();
    let path = (path.iter())
        .map(|f| format!("`{}`", written(&rows[f.index()].name)))
        .collect::<Vec<_>>()
        .join(" -> ");
    let global = global.map_or(" module state".to_string(), |g| {
        format!(" `{}`", written(&g))
    });
    Some(format!(
        "`--workers` needs a `handle` that changes no module state: {path} changes{global}, \
         and each worker has a copy of its own \u{2014} run without `--workers` for one copy"
    ))
}

/// `vyrn dev [--port N] [--workers N]`: builds the manifest's `server` and
/// `client`, serves the server's `handle` with static assets in front (see
/// [`dev_static_path`]), and builds again whenever a file the last build read
/// changes ([`dev_watch`]). `public` defaults to `public`.
fn dev_cmd(call: &Call) -> Outcome {
    let p = Project::of(None, call.flags.clone())?;
    let Some(manifest) = &p.manifest else {
        eprintln!("error: `vyrn dev` needs a vyrn.von with `server` and `client` keys");
        return Err(ExitCode::FAILURE);
    };
    let Some(server_rel) = &manifest.server else {
        eprintln!("error: vyrn.von names no `server`, the module with `handle`");
        return Err(ExitCode::FAILURE);
    };
    let Some(client_rel) = &manifest.client else {
        eprintln!("error: vyrn.von names no `client`, the module to build for the page");
        return Err(ExitCode::FAILURE);
    };
    // Two servers of one project would share `.vyrn-dev`; the second refuses.
    let project = Path::new(&manifest.dir);
    let port_file = vyrn_frontend::manifest::dev_port_file(project);
    let Some(_dev) = failed(vyrn_frontend::manifest::try_lock_dev(project))? else {
        let port = std::fs::read_to_string(&port_file).ok();
        let at = port.map_or(String::new(), |p| {
            format!(" on http://localhost:{}", p.trim())
        });
        eprintln!(
            "error: `vyrn dev` already serves this project{at}; stop it before starting another"
        );
        return Err(ExitCode::FAILURE);
    };
    let _ = std::fs::remove_file(&port_file);
    let server_path = format!("{}/{server_rel}", manifest.dir);
    let client_path = format!("{}/{client_rel}", manifest.dir);
    let public_dir = PathBuf::from(format!("{}/{}", manifest.dir, manifest.public));

    let Some(web_dir) = web_root() else {
        eprintln!("error: could not find the `web/` runtime directory (set VYRN_WEB)");
        return Err(ExitCode::FAILURE);
    };

    let dev_dir = PathBuf::from(format!("{}/.vyrn-dev", manifest.dir));
    if let Err(e) = std::fs::create_dir_all(&dev_dir) {
        eprintln!("error: cannot create {}: {e}", dev_dir.display());
        return Err(ExitCode::FAILURE);
    }
    let wasm_out = dev_dir.join("client.wasm");
    let _ = std::fs::remove_file(&wasm_out); // a stale wasm must not mask a failed build

    let assets = std::sync::Arc::new(DevAssets {
        public_dir,
        web_dir,
        wasm: wasm_out,
        live: std::sync::Arc::new(DevLive::new()),
    });
    let watch = Watch {
        dir: project.to_path_buf(),
        flags: call.flags.clone(),
        workers: false,
        server: server_path,
        client: client_path,
        out: assets.wasm.clone(),
    };
    let build = |workers| {
        let watch = Watch { workers, ..watch };
        let (built, seen) = watch.build();
        let first = built.map_err(|_| ExitCode::FAILURE)?;
        let live = assets.live.clone();
        std::thread::Builder::new()
            .stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES)
            .spawn(move || dev_watch(&watch, &live, seen))
            .map_err(|e| {
                eprintln!("error: cannot start the watcher: {e}");
                ExitCode::FAILURE
            })?;
        Ok(first)
    };
    let public_shown = assets.public_dir.display().to_string();
    serve_loop(call, Some(assets.clone()), build, |port, n| {
        let _ = vyrn_frontend::manifest::write_whole(&port_file, port.to_string().as_bytes());
        eprintln!("dev: serving {server_rel} on http://localhost:{port}");
        eprintln!("dev:   /rpc/*         -> server `handle` (rpcHandle + your pages)");
        eprintln!("dev:   /client.wasm   -> built from {client_rel}");
        eprintln!(
            "dev:   /vyrn-runtime/ -> web runtimes (wasi-min.js, vyrn-gpu.js, vyrn-microphone.js, vyrn-sound.js, vyrn-rpc.js, vyrn-query.js)"
        );
        eprintln!("dev:   /              -> {public_shown}/");
        if let Some(n) = n {
            eprintln!("dev:   workers        -> {n}");
        }
    })
}

/// What one `vyrn dev` build reads its project by: the manifest's directory,
/// the global flags, `--workers`, the two roots, and the client wasm it
/// writes.
struct Watch {
    dir: PathBuf,
    flags: GlobalFlags,
    workers: bool,
    server: String,
    client: String,
    out: PathBuf,
}

impl Watch {
    /// Builds the project: starts the `server` root and writes the `client`
    /// root to `out` as wasm. A failed build changes neither the running
    /// server nor `out`.
    ///
    /// Also returns every file the attempt read, each stamped before its read,
    /// whether or not it succeeded. A build's result depends on these files
    /// alone, so they are the files to watch.
    ///
    /// # Errors
    ///
    /// The text the build printed on stderr.
    fn build(&self) -> (Result<Served, String>, remote::Stamps) {
        let dir = self.dir.to_string_lossy();
        let roots = [
            format!("{dir}/vyrn.von"),
            format!("{dir}/vyrn.lock"),
            self.server.clone(),
            self.client.clone(),
        ]
        .map(|f| {
            let stamp = remote::stamp(&f);
            (f, stamp)
        });
        let mut p = match Project::read_at(&self.dir, self.flags.clone()) {
            Ok(p) => p,
            Err(e) => return (Err(said(e)), roots.into()),
        };
        p.resolver.seen = Some(std::sync::Mutex::new(roots.into()));
        let read = |root: &str| {
            std::fs::read_to_string(root).map_err(|e| said(format!("cannot read {root}: {e}")))
        };
        let built = read(&self.server)
            .and_then(|source| {
                let how = (self.workers, self.flags.profile);
                serve_build(&p, &self.server, &source, how, "dev")
            })
            .and_then(|served| {
                let client = read(&self.client)?;
                // The client runs in the browser, which reads no counter.
                let bytes = loader::unmeasured(|| {
                    let (mut program, world) = p.checked_said(&self.client, &client, |_| {})?;
                    let given = p.page_libraries().map_err(said)?;
                    vyrn_lower::sends::place_in_page(&mut program, &given);
                    p.whole(&self.client, &program, world, &given).map_err(said)
                })?;
                place_wasm(&p, &self.client, bytes, &self.out)
                    .map_err(|()| SEE_TERMINAL.to_string())?;
                Ok(served)
            });
        (
            built,
            (p.resolver.seen.take())
                .map_or_else(Default::default, |s| std::mem::take(&mut *remote::held(&s))),
        )
    }
}

/// How often `vyrn dev` stamps the files the last build read. A change waits
/// until one poll sees nothing new, so a burst of saves makes one build.
const DEV_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Builds again whenever a file in `seen` changes, and publishes each build
/// to `live`. It never returns.
fn dev_watch(watch: &Watch, live: &DevLive, mut seen: remote::Stamps) {
    loop {
        settle(&seen);
        let clock = std::time::Instant::now();
        let (built, read) = watch.build();
        match built {
            Ok(served) => {
                live.publish(served);
                eprintln!("dev: rebuilt in {} ms", clock.elapsed().as_millis());
            }
            Err(failure) => {
                live.fail(failure);
                eprintln!("dev: the build failed; the last good build still serves");
            }
        }
        seen = read;
    }
}

/// Returns once a stamp in `seen` has changed on disk and a poll after it saw
/// no further change.
fn settle(seen: &remote::Stamps) {
    let mut last: Vec<remote::Stamp> = seen.values().cloned().collect();
    let mut moved = false;
    loop {
        std::thread::sleep(DEV_POLL);
        let now: Vec<remote::Stamp> = seen.keys().map(|f| remote::stamp(f)).collect();
        if now != last {
            (moved, last) = (true, now);
        } else if moved {
            return;
        }
    }
}

/// The path of the event stream a page served by `vyrn dev` listens on. No
/// byte a page receives says "vyrn" (docs/decisions.md).
const RELOAD_PATH: &str = "/__reload";

/// What `vyrn dev`'s watcher hands the loops that serve.
struct DevLive {
    /// The number of the build the loops start with.
    first: u64,
    state: std::sync::Mutex<DevState>,
}

struct DevState {
    /// The latest good build's number.
    gen: u64,
    /// That build's server, until the sequential loop takes it. A `Pool`
    /// stays, for every worker.
    served: Option<Served>,
    /// What the latest build printed, if it failed after the latest good one.
    failure: Option<String>,
    /// The pages' open event streams.
    pages: Vec<std::net::TcpStream>,
    /// Wakes each instance that serves, to take a newer build.
    bells: Vec<ops::Bell>,
}

impl DevLive {
    /// The first build's number is the time in milliseconds, so a page that an
    /// earlier `vyrn dev` served reloads too.
    fn new() -> DevLive {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let first = now.map_or(0, |d| d.as_millis() as u64);
        DevLive {
            first,
            state: std::sync::Mutex::new(DevState {
                gen: first,
                served: None,
                failure: None,
                pages: Vec::new(),
                bells: Vec::new(),
            }),
        }
    }

    /// Rings `bell` once at the next good build, and now for one that came
    /// already.
    fn ring(&self, bell: ops::Bell) {
        let mut s = vyrn_frontend::session::locked(&self.state);
        bell.ring();
        s.bells.push(bell);
    }

    /// Publishes a good build and tells every page its number.
    fn publish(&self, served: Served) {
        let mut s = vyrn_frontend::session::locked(&self.state);
        s.gen += 1;
        s.served = Some(served);
        s.failure = None;
        for bell in s.bells.drain(..) {
            bell.ring();
        }
        let event = format!("data: {}\n\n", s.gen);
        tell(&mut s.pages, &event);
    }

    /// Records a failed build and shows every page what it printed.
    fn fail(&self, failure: String) {
        let mut s = vyrn_frontend::session::locked(&self.state);
        let event = fail_event(&failure);
        s.failure = Some(failure);
        tell(&mut s.pages, &event);
    }

    /// Keeps `stream` as a page's event stream: writes the head, the number of
    /// the latest good build, and the failure since it, if any.
    fn listen(&self, stream: &std::net::TcpStream) {
        use std::io::Write;
        let Ok(mut page) = stream.try_clone() else {
            return;
        };
        // A page that stops reading must not stall the watcher.
        let _ = page.set_write_timeout(Some(std::time::Duration::from_secs(1)));
        let mut s = vyrn_frontend::session::locked(&self.state);
        let mut head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\r\ndata: {}\n\n",
            s.gen
        );
        if let Some(failure) = &s.failure {
            head.push_str(&fail_event(failure));
        }
        if page.write_all(head.as_bytes()).is_ok() {
            s.pages.push(page);
        }
    }

    /// The server of a build newer than `gen`, which then names it. The
    /// sequential loop takes the instance; each worker shares the module.
    fn newer(&self, gen: &mut u64) -> Option<Served> {
        let mut s = vyrn_frontend::session::locked(&self.state);
        if s.gen == *gen {
            return None;
        }
        *gen = s.gen;
        match s.served.take()? {
            Served::Pool(m) => {
                s.served = Some(Served::Pool(m.clone()));
                Some(Served::Pool(m))
            }
            one => Some(one),
        }
    }
}

/// Writes `event` to each page and forgets each page whose write fails.
fn tell(pages: &mut Vec<std::net::TcpStream>, event: &str) {
    use std::io::Write;
    pages.retain_mut(|p| p.write_all(event.as_bytes()).is_ok());
}

/// `failure` as a server-sent event named `fail`, one `data:` line per line.
fn fail_event(failure: &str) -> String {
    let mut event = String::from("event: fail\n");
    for line in failure.trim_end().split('\n') {
        event.push_str("data: ");
        event.push_str(line);
        event.push('\n');
    }
    event + "\n"
}

/// The script `vyrn dev` appends to each HTML page, `gen` being the build that
/// served it. The page reloads when its event stream names another build, and
/// shows a failed build's text until the next good one. A parser moves what
/// follows `</html>` into the body.
fn reload_script(gen: u64) -> String {
    format!(
        "<script>(()=>{{const s=new EventSource(\"{RELOAD_PATH}\");\
         s.onmessage=e=>{{if(e.data!==\"{gen}\")location.reload()}};\
         s.addEventListener(\"fail\",e=>{{let p=document.getElementById(\"__reload\");\
         if(!p){{p=document.createElement(\"pre\");p.id=\"__reload\";\
         p.style.cssText=\"position:fixed;left:0;right:0;bottom:0;max-height:50vh;overflow:auto;\
         margin:0;padding:1em;background:#fee;color:#600;font:13px monospace;\
         white-space:pre-wrap;z-index:2147483647\";document.body.append(p)}}\
         p.textContent=e.data}})}})()</script>"
    )
}

/// Static asset roots for `vyrn dev`, and its watcher's state.
struct DevAssets {
    public_dir: PathBuf,
    web_dir: String,
    wasm: PathBuf,
    live: std::sync::Arc<DevLive>,
}

/// What `vyrn dev` answers itself, ahead of `handle`: a `GET` of
/// [`RELOAD_PATH`], which becomes a page's event stream, and a `GET` or `HEAD`
/// that names a static asset. A `POST` is always `handle`'s.
fn dev_front(
    assets: &DevAssets,
    stream: &std::net::TcpStream,
    method: &str,
    path: &str,
) -> sockets::Front {
    use sockets::Front;
    if method == "GET" && path == RELOAD_PATH {
        eprintln!("GET {RELOAD_PATH} -> 200 (events)");
        assets.live.listen(stream);
        return Front::Taken;
    }
    if method != "GET" && method != "HEAD" {
        return Front::Pass;
    }
    let Some(file) = dev_static_path(path, assets) else {
        return Front::Pass;
    };
    match std::fs::read(&file) {
        Ok(bytes) => Front::Answer(200, dev_content_type(&file), bytes),
        Err(_) => Front::Answer(500, "text/plain", b"cannot read asset".to_vec()),
    }
}

/// Resolves a GET path to a static file, or `None` so the request goes to
/// `handle`. In order: `/client.wasm`, `/vyrn-runtime/<name>`, then the public
/// dir (`/` is `index.html`). [`safe_rel`] and [`file_under`] keep the result
/// inside its root.
fn dev_static_path(path: &str, assets: &DevAssets) -> Option<PathBuf> {
    let raw = path.split('?').next().unwrap_or(path);
    if raw.split('/').any(|seg| seg == "..") {
        return None;
    }
    if raw == "/client.wasm" {
        return assets.wasm.is_file().then(|| assets.wasm.clone());
    }
    if let Some(name) = raw.strip_prefix("/vyrn-runtime/") {
        if !name.is_empty() {
            return file_under(Path::new(&assets.web_dir), &safe_rel(name)?);
        }
        return None;
    }
    let rel = if raw == "/" {
        "index.html".to_string()
    } else {
        raw.trim_start_matches('/').to_string()
    };
    file_under(&assets.public_dir, &safe_rel(&rel)?)
}

/// A request path as a relative path that cannot escape by itself: backslashes
/// become `/` before the `..` check, and absolute or drive-letter forms are
/// refused because [`Path::join`] replaces its base for those.
fn safe_rel(name: &str) -> Option<String> {
    let norm = name.replace('\\', "/");
    if norm.starts_with('/') || norm.split('/').any(|seg| seg == "..") {
        return None;
    }
    let b = norm.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return None;
    }
    Some(norm)
}

/// `root` joined with `rel`, if the canonical result is inside the canonical
/// root (symlinks included).
fn file_under(root: &Path, rel: &str) -> Option<PathBuf> {
    let p = root.join(rel);
    let croot = root.canonicalize().ok()?;
    let cp = p.canonicalize().ok()?;
    cp.starts_with(croot).then_some(p)
}

/// The `Content-Type` for a static asset, by extension.
fn dev_content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

/// `vyrn run [file] [args...]`. Generators run in the load, so its time is the
/// first row of the table `run_wasm` prints.
fn run_cmd(call: &Call) -> Outcome {
    let (p, path) = call.root()?;
    let clock = std::time::Instant::now();
    let own = read_source(&path)?;
    let source = with_server_main(own.clone());
    let (program, world) = p.checked(&path, &source)?;
    let load = clock.elapsed();
    let profile = match call.flags.profile {
        None => None,
        Some(how) => {
            let stamp = match own == source {
                true => measured::stamp(&own, &program.module_hashes),
                false => stamp_of(&p, &path, &own).map_err(|_| ExitCode::FAILURE)?,
            };
            Some((load, how, stamp))
        }
    };
    Ok(run_wasm(&p, &path, &program, world, &call.pos, profile))
}

/// `vyrn debug`: a session of [`debugger`], whose editor says what to run.
fn debug_cmd(call: &Call) -> Outcome {
    let flags = call.flags.clone();
    let code = debugger::serve(|launch| debugged(launch, flags));
    Ok(ExitCode::from(code as u8))
}

/// Compiles what `launch` names as `vyrn run` does, with what a debugger reads. The error is
/// the text a run prints.
fn debugged(launch: &debugger::Launch, flags: GlobalFlags) -> Result<debugger::Loaded, String> {
    let read = |what: &str, e: std::io::Error| format!("error: cannot read {what}: {e}\n");
    if let Some(dir) = &launch.cwd {
        std::env::set_current_dir(dir).map_err(|e| read(dir, e))?;
    }
    let dir = (launch.program.as_deref()).and_then(|f| Path::new(f).parent());
    let dir = dir.filter(|d| !d.as_os_str().is_empty());
    let p = Project::read_at(dir.unwrap_or(Path::new(".")), flags).map_err(said)?;
    let path = (launch.program.clone())
        .or_else(|| p.main())
        .ok_or_else(|| {
            said("the launch names no `program`, and there is no vyrn.von with a `main`")
        })?;
    let source = std::fs::read_to_string(&path).map_err(|e| read(&path, e))?;
    let (program, world) = p.checked_said(&path, &with_server_main(source), |_| {})?;
    let types = world.ownership.proto.types().clone();
    let (bytes, info) = (p.translating(&path, &program, |t| {
        vyrn_codegen::direct::compile_debug(&program, world, t)
    }))
    .map_err(said)?;
    let bytes = p
        .with_libraries(&path, &program, bytes, vyrn_cli::foreign::Use::Load)
        .map_err(said)?;
    let file = |f: &vyrn_frontend::ast::Function| f.module.as_ref().map(|m| m.to_string());
    Ok(debugger::Loaded {
        bytes,
        info,
        types,
        declared: (program.functions.iter())
            .map(|f| (file(f), f.line as u32))
            .collect(),
        spellings: (*program.spellings).clone(),
        root: path,
        std_root: p.opts.std_root.clone(),
    })
}

/// Compiles the program and runs it in the embedded wasmtime; the exit code is
/// the guest's. `profile` is the load's time, the instrument and the stamp of the source under
/// `vyrn run --profile` (see [`keep_profile`]).
fn run_wasm(
    p: &Project,
    path: &str,
    program: &vyrn_frontend::ast::Program,
    world: std::sync::Arc<vyrn_lower::World>,
    prog_args: &[String],
    profile: Option<(std::time::Duration, Instrument, String)>,
) -> ExitCode {
    let clock = std::time::Instant::now();
    let table = profile
        .as_ref()
        .map(|_| cost_table(program, &world, path, false).0);
    let record = profile
        .as_ref()
        .zip(table.as_ref())
        .map(|((.., stamp), t)| keep_live(program, t.clone(), path, prog_args, stamp.clone()));
    let bytes = match p.compile(path, program, world) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let compile = clock.elapsed();
    let mut argv = vec![path.to_string()];
    argv.extend(prog_args.iter().cloned());
    let run = wasmrun::Run {
        argv,
        meter: profile.is_some(),
        sampled: matches!(profile, Some((_, Instrument::Time, _))),
        record,
        ..Default::default()
    };
    match wasmrun::run(&bytes, run) {
        Ok(out) => {
            if let (Some((load, _, stamp)), Some(meter), Some(measured), Some(table)) =
                (profile, out.meter.as_ref(), out.profile, table)
            {
                if vyrn_frontend::prof::phases_on() {
                    vyrn_frontend::prof::charge("load", load);
                    vyrn_frontend::prof::charge("compile", compile);
                    vyrn_frontend::prof::charge("translate", meter.translate);
                    vyrn_frontend::prof::charge("instantiate", meter.instantiate);
                    vyrn_frontend::prof::charge("run", meter.run);
                }
                keep_profile(measured, program, &table, &|_| None, path, prog_args, stamp);
            }
            ExitCode::from((out.code & 0xff) as u8)
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The stamp `vyrn profile` compares with, of a root whose `source` a command runs with more
/// after it.
fn stamp_of(p: &Project, path: &str, source: &str) -> Result<String, String> {
    let program = p.checked_said(path, source, |_| {})?.0;
    Ok(measured::stamp(source, &program.module_hashes))
}

/// Saves what a server measured so far as the last run of `path`, so `vyrn profile` in another
/// terminal reports it while the server runs. The first time, it says so.
fn keep_live(
    program: &vyrn_frontend::ast::Program,
    table: Vec<CostFn>,
    path: &str,
    args: &[String],
    stamp: String,
) -> wasmrun::Keep {
    let (program, path, args) = (program.clone(), path.to_string(), args.to_vec());
    let said = std::sync::Once::new();
    std::sync::Arc::new(move |mut measured: Profile| {
        measured.root = path.clone();
        place_profile(&mut measured, &program, &table, &|_| None);
        (measured.stamp, measured.args) = (stamp.clone(), args.clone());
        measured::save(&vyrn_frontend::manifest::profile_dir(), measured);
        said.call_once(|| eprintln!("profiling: `vyrn profile {path}` answers while this runs"));
    })
}

/// Saves `measured`, once [`place_profile`] filled it, as the last run of `path` and prints its
/// report to stderr.
fn keep_profile(
    mut measured: Profile,
    program: &vyrn_frontend::ast::Program,
    table: &[CostFn],
    spelled: &dyn Fn(&str) -> Option<String>,
    path: &str,
    args: &[String],
    stamp: String,
) {
    measured.root = path.to_string();
    place_profile(&mut measured, program, table, spelled);
    measured.stamp = stamp;
    measured.args = args.to_vec();
    if let Some(by) = measured.leading(&measured.whole()) {
        eprint!("{}", profile::report(&measured, by, profile::ROWS));
        eprintln!("\nmore: vyrn profile {path} [--function name] [--by metric] [--json]");
    }
    measured::save(&vyrn_frontend::manifest::profile_dir(), measured);
}

/// Adds to `measured`, whose root is set, what only the program knows: where each function is
/// declared, what each allocating row does ([`insight::table`]) and the source text of each
/// sampled line. `spelled` renames a function the driver made.
fn place_profile(
    measured: &mut Profile,
    program: &vyrn_frontend::ast::Program,
    table: &[CostFn],
    spelled: &dyn Fn(&str) -> Option<String>,
) {
    // A default counts in the function it belongs to. A lambda is no part of its own.
    let full = |f: &str| vyrn_frontend::ast::full_name(f).map(str::to_string);
    measured.fold(&|f| full(f).filter(|_| !f.starts_with('@')));
    let path = measured.root.clone();
    // A command may run a root with more after it, which is in no file.
    let end = std::fs::read_to_string(&path).map_or(usize::MAX, |s| s.lines().count());
    let declared: QuickMap<&str, &vyrn_frontend::ast::Function> =
        (program.functions.iter()).map(|f| (&*f.name, f)).collect();
    for f in &mut measured.funcs {
        let Some(d) = declared
            .get(f.name.as_str())
            .filter(|d| d.line > 0 && (d.module.is_some() || d.line <= end))
        else {
            continue;
        };
        f.file = Some(
            d.module
                .as_ref()
                .map_or(path.to_string(), |m| m.to_string()),
        );
        f.line = d.line as u32;
    }
    let mut sources: QuickMap<String, Vec<String>> = QuickMap::default();
    let rows: QuickMap<&str, _> = (table.iter())
        .map(|(id, rows)| (&*program.functions[id.index()].name, rows))
        .collect();
    for l in &mut measured.lines {
        let f = &measured.funcs[l.func];
        // A sample at the function's entry.
        if l.line == 0 && l.what.is_empty() {
            l.line = f.line;
        }
        let same = |k: &&(u32, insight::Verb)| k.0 == l.line && k.1.word() == l.what;
        let row = rows
            .get(f.name.as_str())
            .and_then(|r| Some((r.keys().find(same)?, r)));
        if let Some((key, rows)) = row {
            l.text = rows[key].text(key.1);
        } else if let (true, Some(file)) = (l.what.is_empty() && l.line > 0, &f.file) {
            let text = sources.entry(file.clone()).or_insert_with(|| {
                let text = std::fs::read_to_string(file).unwrap_or_default();
                text.lines().map(|l| l.trim().to_string()).collect()
            });
            l.text = text.get(l.line as usize - 1).cloned().unwrap_or_default();
        }
    }
    for f in &mut measured.funcs {
        let shown = spelled(&f.name).or_else(|| full(&f.name));
        f.name = shown.unwrap_or(std::mem::take(&mut f.name));
    }
}

/// `file` as an absolute path with `/`, or as given when it is no file.
fn absolute(file: &str) -> String {
    std::fs::canonicalize(file).map_or(file.to_string(), |p| dos_to_slash(&p.to_string_lossy()))
}

/// `vyrn profile [file]`: answers from the last run `--profile` saved. It says on stderr when the
/// source changed since, or no longer checks.
fn profile_cmd(call: &Call) -> Outcome {
    let (project, path) = call.root()?;
    let refuse = |e: String| call.refuse(&e);
    let p = measured::last(&path).ok_or_else(|| {
        refuse(format!(
            "no saved run; `vyrn run --profile {path}` makes one"
        ))
    })?;
    let source = read_source(&path)?;
    let now = (project.checked(&path, &source).ok())
        .map(|(program, _)| measured::stamp(&source, &program.module_hashes));
    if now.as_deref() != Some(&*p.stamp) {
        eprintln!("note: {path} or an import changed since this run");
    }
    let rows = call.parsed::<usize>("--rows", "a count")?;
    let base = match call.value("--compare") {
        None => None,
        Some(file) => {
            Some(Profile::parse(&read_source(file)?).map_err(|e| refuse(format!("{file}: {e}")))?)
        }
    };
    if let Some(out) = call.value("-o") {
        let text = profile::export(&p, out).map_err(refuse)?;
        std::fs::write(out, text).map_err(|e| refuse(format!("cannot write {out}: {e}")))?;
        println!("wrote {out}");
        return Ok(ExitCode::SUCCESS);
    }
    if call.has("--json") {
        print!("{}", p.json());
        return Ok(ExitCode::SUCCESS);
    }
    let ask = profile::Ask {
        by: call.value("--by"),
        function: call.value("--function"),
        rows,
        base,
    };
    print!("{}", profile::answer(&p, &ask).map_err(refuse)?);
    Ok(ExitCode::SUCCESS)
}

fn build(call: &Call) -> Outcome {
    let wasm = match call.value("--target") {
        None => false,
        Some("wasm" | "wasm32-wasi") => true,
        Some(other) => {
            return Err(call.refuse(&format!("unknown target `{other}` (expected `wasm`)")))
        }
    };
    if call.has("--quick") {
        vyrn_lower::check::keep();
    }
    let (mut p, path) = call.root()?;
    // A wasm module runs in a page unless its artifact says where else.
    let artifact = (p.opts.artifacts.as_ref()).and_then(|m| m.artifact_for(&dos_to_slash(&path)));
    let page = artifact.is_none_or(|a| a.target == vyrn_frontend::artifacts::Target::Browser);
    p.opts.runs = match wasm {
        true if page => Runs::Page,
        true => Runs::Engine,
        false => Runs::Native,
    };
    (p.clang, p.quick) = (call.has("--clang"), call.has("--quick"));
    p.builds = true;
    let library = artifact
        .filter(|a| a.target == vyrn_frontend::artifacts::Target::Library)
        .cloned();
    if let Some(of) = library {
        if wasm || p.clang {
            return Err(call.refuse("a library has no `--target` and no `--clang`"));
        }
        return build_library(&p, &path, &of, call.value("-o"));
    }
    build_to(&p, &path, call.value("-o"), wasm)
}

/// The machines a library has code for, as `MachineCode` of `std/foreign` names them.
const MACHINES: [(&str, &str, vyrn_x64::target::Arch, vyrn_x64::target::Abi); 6] = {
    use vyrn_x64::target::{Abi, Arch};
    [
        ("x86_64", "unix", Arch::X64, Abi::SysV),
        ("x86_64", "windows", Arch::X64, Abi::Windows),
        ("x86_64", "apple", Arch::X64, Abi::Apple),
        ("aarch64", "unix", Arch::A64, Abi::SysV),
        ("aarch64", "windows", Arch::A64, Abi::Windows),
        ("aarch64", "apple", Arch::A64, Abi::Apple),
    ]
};

/// Builds the entry `path` of the artifact `of` as a package of another language, by default in the
/// folder of the artifact's name in the working directory.
fn build_library(
    p: &Project,
    path: &str,
    of: &vyrn_frontend::artifacts::Artifact,
    out: Option<&str>,
) -> Outcome {
    let (entry, _) = p.checked(path, &read_source(path)?)?;
    // The module that calls the entry stands beside it, under a name no file has.
    let root = format!("{}.exports", dos_to_slash(path));
    let exports = vyrn_frontend::exports::of(&entry, &root, &p.opts).map_err(|refused| {
        p.say(&refused, &dos_to_slash(path), "");
        ExitCode::FAILURE
    })?;
    let own = Some(root.clone());
    let (loaded, warnings) = p.load(&root, &exports.root, |o| o.exports = own, &|_| false);
    // Whether a function waits shows at the call that the written module makes of it.
    if let Err(diags) = &loaded {
        let waits = vyrn_frontend::exports::waiting(&entry, diags);
        if !waits.is_empty() {
            p.say(&waits, &dos_to_slash(path), "");
            return Err(ExitCode::FAILURE);
        }
    }
    let (program, world) =
        (p.reported(&root, (loaded, warnings))).map_err(|_| ExitCode::FAILURE)?;
    let state = vyrn_frontend::exports::keeps_state(&program);
    let module = failed(p.bare(&root, &program, world))?;
    let threads = vyrn_frontend::par::threads();
    let missing = vyrn_frontend::trap::extern_unavailable;
    let mut code = Vec::new();
    for (processor, system, arch, abi) in MACHINES {
        let piece = vyrn_x64::program::piece(&module, arch, abi, threads, missing);
        let piece = failed(piece.map_err(|e| format!("a library cannot have {e}")))?;
        code.push(vyrn_codegen::foreign::Machine {
            processor,
            system,
            code: piece.bytes,
            calls: piece.calls,
        });
    }
    let shown = p
        .opts
        .artifacts
        .as_ref()
        .map(|m| m.display_path(&dos_to_slash(path)));
    let shown = shown.unwrap_or_else(|| path.to_string());
    let lit =
        vyrn_codegen::foreign::exported_expr((&of.name, &shown), (&entry, state), &exports, &code);
    let (engine, file) = (engine(), dos_to_slash(path));
    let by = of.by.as_deref().unwrap_or_default();
    let project = p.manifest.as_ref().map_or("", |m| m.dir.as_str());
    let by = (by, "exports", &*format!("{project}/vyrn.von"));
    let linker = (file.as_str(), &p.opts, &p.resolver as _);
    let answer = vyrn_frontend::gen::foreign_library(&entry, by, &lit, Some(&*engine), linker);
    let files = answer.and_then(|a| vyrn_codegen::foreign::written(&a));
    let files = failed(files.map_err(|why| format!("artifact `{}`: {why}", of.name)))?;
    let out = Path::new(out.unwrap_or(&of.name));
    failed(write_package(out, &files))?;
    println!("wrote {}", out.display());
    Ok(ExitCode::SUCCESS)
}

/// Writes `files` to the folder `out`. A file that a build did not write, as its first line says,
/// stays as it is, and none is written then.
fn write_package(out: &Path, files: &[(String, String)]) -> Result<(), String> {
    const MARK: &str = "vyrn build";
    let marked = |text: &str| text.lines().next().is_some_and(|l| l.contains(MARK));
    let mut old = Vec::new();
    for (name, text) in files {
        let path = out.join(name);
        let plain = Path::new(name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if !plain || !marked(text) {
            return Err(format!(
                "its module writes `{name}`, whose first line has to name `{MARK}`"
            ));
        }
        let there = match std::fs::read(&path) {
            Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        if there.as_deref().is_some_and(|t| !marked(t)) {
            return Err(format!(
                "{} is a file of yours, which the build would write over: name another folder with `-o`",
                path.display()
            ));
        }
        old.push(there);
    }
    for ((name, text), old) in files.iter().zip(old) {
        // A file that stays the same keeps its time, so Cargo builds nothing again.
        if old.as_deref() == Some(text) {
            continue;
        }
        let path = out.join(name);
        let dir = path.parent().unwrap_or(out);
        std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

/// The file name of `path` without its extension, which names a build.
fn stem(path: &str) -> &str {
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str());
    stem.unwrap_or("a")
}

/// Builds `path` to `out`, by default its stem in the working directory: the
/// module itself under `wasm`, else a native executable.
fn build_to(p: &Project, path: &str, out: Option<&str>, wasm: bool) -> Outcome {
    // Before the compile, so a missing tool fails first. A wasm build takes none.
    let tools = match wasm {
        true => None,
        false => Some(p.tools(path)?),
    };
    let source = with_server_main(read_source(path)?);
    let (mut program, world) = p.checked(path, &source)?;
    let stem = stem(path);
    let out_path = out.map(str::to_string).unwrap_or_else(|| {
        if wasm {
            format!("{stem}.wasm")
        } else if cfg!(windows) {
            format!("{stem}.exe")
        } else {
            stem.to_string()
        }
    });

    // The emitter's module, written as is. The native route starts from the
    // same bytes.
    if let Some(tools) = tools {
        build_wasm2c(p, path, &program, world, &out_path, tools).map_err(|()| ExitCode::FAILURE)?;
    } else {
        let given = match p.opts.runs {
            Runs::Page => failed(p.page_libraries())?,
            _ => Vec::new(),
        };
        vyrn_lower::sends::place_in_page(&mut program, &given);
        let bytes = failed(p.whole(path, &program, world, &given))?;
        place_wasm(p, path, bytes, Path::new(&out_path)).map_err(|()| ExitCode::FAILURE)?;
    }
    println!("wrote {out_path}");
    Ok(ExitCode::SUCCESS)
}

/// Refuses a wasm module that calls a library which neither it nor its host has. `given` are the
/// libraries of a page.
fn calls_only(bytes: &[u8], given: &[String]) -> Result<(), String> {
    for r in vyrn_cli::foreign::rows(bytes)? {
        let (name, library) = (vyrn_frontend::foreign::spoken(&r.import), &r.library);
        if library != vyrn_frontend::foreign::HOST && !given.contains(library) {
            return Err(format!(
                "`{name}` calls the library `{library}`, and a wasm module has it only with \
                 `page: true` in vyrn.von: build it without `--target`, or run it with `vyrn run`"
            ));
        }
    }
    Ok(())
}

/// Refuses a wasm module with a call that another thread makes.
fn never_waits(bytes: &[u8]) -> Result<(), String> {
    for r in vyrn_cli::foreign::rows(bytes)?.iter().filter(|r| r.waits) {
        let (name, library) = (vyrn_frontend::foreign::spoken(&r.import), &r.library);
        return Err(format!(
            "`{name}` of the library `{library}` has `effects waits`, which makes its call on \
             another thread, and a page has none for it: leave the clause out"
        ));
    }
    Ok(())
}

/// Writes the wasm `bytes` built from `path` to `out` through a stage beside
/// it, after `wasm-opt` under `--wasm-opt`. Prints its own error.
fn place_wasm(p: &Project, path: &str, bytes: Vec<u8>, out: &Path) -> Result<(), ()> {
    let stage = vyrn_frontend::manifest::stage_beside(out);
    let built = match std::fs::write(&stage, bytes) {
        Err(e) => {
            eprintln!("error: cannot write {}: {e}", out.display());
            Err(())
        }
        Ok(()) if p.flags.wasm_opt => wasm_opt(&source_dir(path), &stage),
        Ok(()) => Ok(()),
    };
    place_built(&stage, out, built)
}

/// Renames a finished `stage` over `out`, so a reader of `out` sees the old
/// build or the new one, never a part; removes the stage of a failed build.
fn place_built(stage: &Path, out: &Path, built: Result<(), ()>) -> Result<(), ()> {
    let placed = built.and_then(|()| {
        std::fs::rename(stage, out)
            .map_err(|e| eprintln!("error: cannot write {}: {e}", out.display()))
    });
    if placed.is_err() {
        let _ = std::fs::remove_file(stage);
    }
    placed
}

/// Returns the directory a build's tools are looked up from: the source's,
/// else the working directory.
fn source_dir(path: &str) -> PathBuf {
    Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Rewrites the module at `wasm` in place with `wasm-opt -O3`. It runs only
/// under `--wasm-opt`.
fn wasm_opt(start: &Path, wasm: &Path) -> Result<(), ()> {
    let exe = match vyrn_codegen::toolchain::wasm_opt_from(start) {
        Ok(Some((exe, _))) => exe,
        Ok(None) => {
            eprintln!(
                "error: --wasm-opt could not find `wasm-opt`. Pin `binaryen` in vyrn.von's \
                 `toolchain`, unpack a Binaryen release under tools/ \
                 (tools/binaryen-version_<n>/bin/wasm-opt) or set VYRN_WASM_OPT to the executable."
            );
            return Err(());
        }
        Err(e) => {
            eprintln!("error: {e}");
            return Err(());
        }
    };
    let st = Command::new(&exe)
        .arg("-O3")
        .args(vyrn_codegen::toolchain::WASM_OPT_FEATURES)
        .arg(wasm)
        .arg("-o")
        .arg(wasm)
        .status();
    match st {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => {
            eprintln!("error: wasm-opt exited with {s}");
            Err(())
        }
        Err(e) => {
            eprintln!("error: failed to run wasm-opt ({}): {e}", exe.display());
            Err(())
        }
    }
}

/// Writes `program` to `path` as a file this machine runs.
fn write_program(path: &Path, program: &[u8]) -> Result<(), ()> {
    let mut how = std::fs::OpenOptions::new();
    how.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o777);
    how.open(path)
        .and_then(|mut f| std::io::Write::write_all(&mut f, program))
        .map_err(|e| eprintln!("error: cannot write {}: {e}", path.display()))
}

/// What the clang build of a program needs. It is asked for while the program is
/// loaded and checked, since each tool answers `--version`, which costs 10 ms and
/// more, and a program that is refused waits for none. Where Vyrn's own generator
/// writes the program, the build asks late, if at all.
struct Tools {
    /// Whether Vyrn's own generator writes the program.
    own: bool,
    target: NativeTarget,
    wasm2c: Option<std::thread::JoinHandle<Wasm2cFound>>,
}

type Wasm2cFound = Result<Option<vyrn_codegen::toolchain::Wasm2c>, String>;

impl Tools {
    fn ask(target: NativeTarget, path: &str) -> Tools {
        let start = source_dir(path);
        // `find_clang` keeps its answer, so the build that needs it waits there.
        std::thread::spawn(find_clang);
        let wasm2c = std::thread::spawn(move || vyrn_codegen::toolchain::wasm2c_from(&start));
        Tools {
            own: false,
            target,
            wasm2c: Some(wasm2c),
        }
    }

    fn late(target: NativeTarget) -> Tools {
        Tools {
            own: true,
            target,
            wasm2c: None,
        }
    }

    /// `wasm2c`, the folder of simde, and clang, looked for from `start`. Prints its
    /// own error.
    fn found(
        self,
        start: &Path,
    ) -> Result<(vyrn_codegen::toolchain::Wasm2c, PathBuf, PathBuf), ()> {
        let asked = match self.wasm2c {
            Some(t) => t.join().unwrap_or_else(|p| std::panic::resume_unwind(p)),
            None => vyrn_codegen::toolchain::wasm2c_from(start),
        };
        let w2c = match asked {
            Ok(Some(t)) => t,
            Ok(None) => {
                eprintln!(
                    "error: could not find `wasm2c`. Unpack a wabt release under tools/ \
                     (tools/wabt-<version>/bin/wasm2c) or set VYRN_WASM2C to the executable."
                );
                return Err(());
            }
            Err(e) => {
                eprintln!("error: {e}");
                return Err(());
            }
        };
        let Some((simde, _)) = vyrn_codegen::toolchain::simde_from(start) else {
            eprintln!(
                "error: could not find simde. Unpack a simde release under tools/ \
                 (tools/simde/simde/wasm/simd128.h) or set VYRN_SIMDE to the directory that \
                 holds `simde/`."
            );
            return Err(());
        };
        let clang = match find_clang() {
            Some(c) => c,
            None => {
                eprintln!(
                    "error: could not find `clang`. Install LLVM and put clang on PATH, \
                     or set the CLANG environment variable to its full path."
                );
                return Err(());
            }
        };
        Ok((w2c, simde, clang))
    }
}

/// The native route. Vyrn writes the executable itself ([`nativec::ready`]), if it can
/// and [`Project::tools`] says so. Otherwise the program's wasm goes through wasm2c to C,
/// compiled by clang with the WASI host and wabt's wasm-rt. Under `optimize` the module
/// passes through [`wasm_opt`] first.
///
/// The module stays beside the output as `<out>.wasm`.
fn build_wasm2c(
    p: &Project,
    path: &str,
    program: &vyrn_frontend::ast::Program,
    world: std::sync::Arc<vyrn_lower::World>,
    out_path: &str,
    tools: Tools,
) -> Result<(), ()> {
    let optimize = p.flags.wasm_opt;
    let start = source_dir(path);
    let target = tools.target;
    // Vyrn's own generator needs them only for what it does not write.
    let own = tools.own;
    let tools = match own {
        true => Err(tools),
        false => Ok(tools.found(&start)?),
    };

    let mut bytes = match p.bare(path, program, world) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return Err(());
        }
    };
    let out = PathBuf::from(out_path);
    let wasm_path = out.with_extension("wasm");
    std::fs::write(&wasm_path, &bytes)
        .map_err(|e| eprintln!("error: cannot write {}: {e}", wasm_path.display()))?;
    if optimize {
        wasm_opt(&start, &wasm_path)?;
        bytes = std::fs::read(&wasm_path)
            .map_err(|e| eprintln!("error: cannot read {}: {e}", wasm_path.display()))?;
    }
    let said = |e: String| eprintln!("error: {e}");
    let foreign = vyrn_cli::foreign::rows(&bytes).map_err(said)?;
    if own {
        let whole = p.with_libraries(path, program, bytes.clone(), vyrn_cli::foreign::Use::Link);
        let whole = whole.map_err(said)?;
        let libraries = vyrn_cli::foreign::built(&whole).map_err(said)?;
        match nativec::ready(&bytes, &foreign, &libraries) {
            Ok(program) => {
                let stage = vyrn_frontend::manifest::stage_beside(&out);
                return place_built(&stage, &out, write_program(&stage, &program));
            }
            Err(nativec::Unready::Library(why)) => return Err(said(why)),
            Err(nativec::Unready::Clang(why)) => {
                eprintln!("note: clang builds this program, because of {why}")
            }
        }
    }
    let (w2c, simde, clang) = tools.or_else(|t| t.found(&start))?;
    let native = nativec::Native::open(&clang, &w2c, &simde, target)?;
    let bytes = p
        .with_libraries(path, program, bytes, vyrn_cli::foreign::Use::Clang)
        .map_err(said)?;
    let c = (vyrn_cli::foreign::built(&bytes))
        .and_then(|libraries| vyrn_cli::foreign::build(&libraries))
        .map_err(said)?;
    let nativec::Objects { paths, uses } = native.program(&bytes, &foreign)?;
    let stage = vyrn_frontend::manifest::stage_beside(&out);
    // The link order fixes where the program's functions land.
    let mut cmd = native.cc();
    cmd.args(&paths)
        .arg(native.runtime("wasm-rt-impl")?)
        .arg(native.host_part("memory", vyrn_x64::WASM2C_MEMORY_C)?);
    if uses.throws {
        cmd.arg(native.runtime("wasm-rt-exceptions-impl")?);
    }
    // Only a module that starts a host operation links its source.
    if !uses.ops.is_empty() {
        cmd.arg(native.host_part("ops", vyrn_codegen::toolchain::WASI_OPS_C)?);
    }
    for x in &uses.ops {
        match x.as_str() {
            // `fetch` is answered beside the event loop, and `tls` links more than a source.
            "fetch" | "tls" => continue,
            "socket" => cmd.arg(native.host_part(x, vyrn_codegen::toolchain::WASI_SOCKET_C)?),
            "process" => cmd.arg(native.host_part(x, vyrn_codegen::toolchain::WASI_PROCESS_C)?),
            "foreign" => cmd.arg(native.host_part(x, vyrn_codegen::toolchain::WASI_FOREIGN_C)?),
            _ => unreachable!("the host operation `{x}` has no native source"),
        };
    }
    if uses.op("tls") {
        cmd.args(native.tls(trusted_test_root()?.as_deref())?);
    }
    cmd.args(&c.paths).args(&c.link);
    cmd.arg("-o").arg(&stage);
    native_link_flags(&mut cmd, &uses);
    let linked = match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => {
            eprintln!("error: clang exited with {s}");
            Err(())
        }
        Err(e) => {
            eprintln!("error: failed to run clang ({}): {e}", clang.display());
            Err(())
        }
    };
    place_built(&stage, &out, linked)
}

include!("syslibs.rs");

/// The PEM certificate `VYRN_TEST_TLS_ROOT` names, which a native build that sends requests
/// trusts beside the Mozilla roots: the test harness's root for its own server. The built
/// binary carries no switch; the build says so on stderr whenever it takes one.
fn trusted_test_root() -> Result<Option<String>, ()> {
    let Some(path) = std::env::var_os("VYRN_TEST_TLS_ROOT") else {
        return Ok(None);
    };
    let pem = std::fs::read_to_string(&path).map_err(|e| {
        eprintln!(
            "error: VYRN_TEST_TLS_ROOT: cannot read {}: {e}",
            Path::new(&path).display()
        )
    })?;
    eprintln!(
        "warning: this build trusts an extra TLS root from VYRN_TEST_TLS_ROOT ({})",
        Path::new(&path).display()
    );
    Ok(Some(pem))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `docs/tooling.md` names each command of the table as `` `vyrn <name>``,
    /// names no other, and spells every flag the table declares.
    #[test]
    fn the_tooling_doc_indexes_every_command_and_flag() {
        let doc = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/tooling.md"
        ))
        .expect("docs/tooling.md");
        let word = |c: char| c.is_ascii_lowercase() || c == '-';
        let mut named: Vec<&str> = doc
            .match_indices("`vyrn ")
            .map(|(i, m)| &doc[i + m.len()..])
            .map(|rest| &rest[..rest.find(|c| !word(c)).unwrap_or(rest.len())])
            .filter(|w| !w.is_empty() && !w.starts_with('-'))
            .collect();
        named.sort();
        named.dedup();
        let mut commands: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        commands.sort();
        assert_eq!(named, commands, "docs/tooling.md and COMMANDS disagree");
        let flags = GLOBAL_FLAGS
            .iter()
            .chain(COMMANDS.iter().flat_map(|c| c.flags));
        for Flag(name, _, _) in flags {
            let spelled = doc.match_indices(name).any(|(i, _)| {
                !doc[i + name.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-')
            });
            assert!(spelled, "docs/tooling.md never spells {name}");
        }
    }

    fn table(entries: &[(&str, f64)]) -> Vec<(String, f64)> {
        entries.iter().map(|(n, m)| (n.to_string(), *m)).collect()
    }

    #[test]
    fn a_uniformly_slower_host_is_corrected_away() {
        let base: Vec<(String, f64)> = (0..10).map(|i| (format!("b{i}"), 100.0)).collect();
        let run: Vec<(String, f64)> = (0..10).map(|i| (format!("b{i}"), 130.0)).collect();
        assert!((bench_host_scale(&run, &base) - 1.3).abs() < 1e-9);
        let (v, regressed) = bench_verdicts(&run, &base, 2.0, &[]);
        assert_eq!(regressed, 0);
        assert!(v.iter().all(|(_, x)| matches!(x, Verdict::Ok)));
    }

    #[test]
    fn one_regressed_row_survives_the_host_correction() {
        let base: Vec<(String, f64)> = (0..10).map(|i| (format!("b{i}"), 100.0)).collect();
        let mut run: Vec<(String, f64)> = (0..10).map(|i| (format!("b{i}"), 130.0)).collect();
        run[3].1 = 300.0;
        let (v, regressed) = bench_verdicts(&run, &base, 2.0, &[]);
        assert_eq!(regressed, 1);
        match v.iter().find(|(n, _)| n == "b3").map(|(_, x)| x) {
            Some(Verdict::Regressed(f)) => assert!((f - 300.0 / 130.0).abs() < 1e-9),
            other => panic!("expected b3 regressed, got {other:?}"),
        }
    }

    #[test]
    fn a_small_file_compares_raw_because_its_median_is_the_regression() {
        let base = table(&[("a", 100.0), ("b", 100.0), ("c", 100.0)]);
        let run = table(&[("a", 300.0), ("b", 300.0), ("c", 300.0)]);
        assert_eq!(bench_host_scale(&run, &base), 1.0);
        assert_eq!(bench_verdicts(&run, &base, 2.0, &[]).1, 3);
    }

    #[test]
    fn an_ungated_bench_is_reported_and_not_counted() {
        let base = table(&[("slow", 100.0), ("other", 100.0)]);
        let run = table(&[("slow", 900.0), ("other", 900.0)]);
        let ungated = vec!["slow".to_string()];
        let (v, regressed) = bench_verdicts(&run, &base, 2.0, &ungated);
        assert_eq!(regressed, 1, "only `other` counts");
        let slow = v.iter().find(|(n, _)| n == "slow").map(|(_, x)| x.render());
        assert!(matches!(
            v.iter().find(|(n, _)| n == "slow").map(|(_, x)| x),
            Some(Verdict::Ungated(_))
        ));
        assert!(slow.is_some_and(|r| r.contains("x9.00") && r.contains("not gated")));
    }

    #[test]
    fn the_ungate_list_reads_names_and_ignores_reasons() {
        let text = "# why this file exists

copy of a 1000-element Array<Int64>, 1000 times
   # indented
another bench   # trailing reason
";
        assert_eq!(
            bench_ungate_list(text),
            vec![
                "copy of a 1000-element Array<Int64>, 1000 times".to_string(),
                "another bench".to_string(),
            ]
        );
    }

    #[test]
    fn within_threshold_is_ok() {
        let run = table(&[("a", 100.0)]);
        let base = table(&[("a", 100.0)]);
        let (v, regressed) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(v, vec![("a".to_string(), Verdict::Ok)]);
        assert_eq!(regressed, 0);
    }

    #[test]
    fn exactly_at_threshold_is_ok_not_regressed() {
        let run = table(&[("a", 150.0)]);
        let base = table(&[("a", 100.0)]);
        let (v, regressed) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(v, vec![("a".to_string(), Verdict::Ok)]);
        assert_eq!(regressed, 0);
    }

    #[test]
    fn beyond_threshold_regresses_with_the_factor() {
        let run = table(&[("a", 250.0)]);
        let base = table(&[("a", 100.0)]);
        let (v, regressed) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(v, vec![("a".to_string(), Verdict::Regressed(2.5))]);
        assert_eq!(regressed, 1);
    }

    #[test]
    fn threshold_arithmetic_uses_the_supplied_factor() {
        let run = table(&[("a", 200.0)]);
        let base = table(&[("a", 100.0)]);
        assert_eq!(bench_verdicts(&run, &base, 1.5, &[]).1, 1);
        assert_eq!(bench_verdicts(&run, &base, 3.0, &[]).1, 0);
    }

    #[test]
    fn a_run_bench_absent_from_baseline_is_new() {
        let run = table(&[("a", 100.0)]);
        let base = table(&[]);
        let (v, regressed) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(v, vec![("a".to_string(), Verdict::New)]);
        assert_eq!(regressed, 0);
    }

    #[test]
    fn a_baseline_bench_absent_from_run_is_missing_from_run() {
        let run = table(&[("a", 100.0)]);
        let base = table(&[("a", 100.0), ("ghost", 100.0)]);
        let (v, _) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(
            v,
            vec![
                ("a".to_string(), Verdict::Ok),
                ("ghost".to_string(), Verdict::MissingFromRun),
            ]
        );
    }

    #[test]
    fn run_verdicts_preserve_declaration_order() {
        let run = table(&[("c", 100.0), ("a", 100.0), ("b", 100.0)]);
        let base = table(&[("a", 100.0), ("b", 100.0), ("c", 100.0)]);
        let (v, _) = bench_verdicts(&run, &base, 1.5, &[]);
        let names: Vec<&str> = v.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["c", "a", "b"]);
    }

    #[test]
    fn zero_baseline_min_is_new_not_a_division_by_zero() {
        let run = table(&[("a", 100.0)]);
        let base = table(&[("a", 0.0)]);
        let (v, regressed) = bench_verdicts(&run, &base, 1.5, &[]);
        assert_eq!(v, vec![("a".to_string(), Verdict::New)]);
        assert_eq!(regressed, 0);
    }

    #[test]
    fn placeholder_baseline_is_detected() {
        let flagged =
            vyrn_frontend::schema::parse_json(r#"{"placeholder":true,"benches":[]}"#).unwrap();
        assert!(baseline_is_placeholder(&flagged));
        let empty = vyrn_frontend::schema::parse_json(r#"{"benches":[]}"#).unwrap();
        assert!(baseline_is_placeholder(&empty));
        let real =
            vyrn_frontend::schema::parse_json(r#"{"benches":[{"name":"a","minNs":10}]}"#).unwrap();
        assert!(!baseline_is_placeholder(&real));
    }

    #[test]
    fn min_table_extracts_name_and_min_in_order() {
        let doc = vyrn_frontend::schema::parse_json(
            r#"{"backend":"native","opt":"O2","benches":[
                {"name":"a","minNs":10,"medianNs":11,"meanNs":12,"samples":31,"iters":64},
                {"name":"b","minNs":20,"medianNs":21,"meanNs":22,"samples":31,"iters":64}
            ]}"#,
        )
        .unwrap();
        let t = bench_min_table(&doc).unwrap();
        assert_eq!(t, vec![("a".to_string(), 10.0), ("b".to_string(), 20.0)]);
    }

    #[test]
    fn min_table_rejects_a_non_report() {
        let doc = vyrn_frontend::schema::parse_json(r#"{"nope":1}"#).unwrap();
        assert!(bench_min_table(&doc).is_none());
    }

    #[test]
    fn default_native_target_is_v2_on_x86_64_and_absent_elsewhere() {
        assert_eq!(DEFAULT_NATIVE_TARGET, NativeTarget::V2);
        if cfg!(target_arch = "x86_64") {
            assert_eq!(DEFAULT_NATIVE_TARGET.march(), Some("x86-64-v2"));
        } else {
            assert_eq!(DEFAULT_NATIVE_TARGET.march(), None);
            for t in [
                NativeTarget::V1,
                NativeTarget::V3,
                NativeTarget::V4,
                NativeTarget::Native,
            ] {
                assert_eq!(t.march(), None);
            }
        }
    }

    #[test]
    fn native_target_parses_only_the_curated_set() {
        assert_eq!(NativeTarget::parse("v3"), Some(NativeTarget::V3));
        assert_eq!(NativeTarget::parse("native"), Some(NativeTarget::Native));
        for bad in ["", "V2", "x86-64-v2", "haswell", "v5", "-march=native"] {
            assert_eq!(NativeTarget::parse(bad), None, "{bad} must not parse");
        }
    }

    #[test]
    fn every_native_build_disables_fp_contraction() {
        for t in [
            NativeTarget::V1,
            NativeTarget::V2,
            NativeTarget::V3,
            NativeTarget::V4,
            NativeTarget::Native,
        ] {
            let mut cmd = Command::new("clang");
            native_compile_flags(&mut cmd, t);
            let args: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert!(
                args.iter().any(|a| a == "-ffp-contract=off"),
                "{t:?} lost the parity flag"
            );
            assert!(args.iter().any(|a| a == "-O2"), "{t:?} lost -O2");
        }
    }

    #[test]
    fn apply_edits_counts_columns_in_characters_and_runs_from_the_end() {
        let text = "let \u{3b4}ata = read()\nprint(\u{3b4}ata) print(\u{3b4}ata)\n";
        let copy = |line, col| Fix::Copy { line, col };
        let fixed = apply_edits(text, &[copy(2, 11), copy(2, 23)]).unwrap();
        assert_eq!(
            fixed,
            "let \u{3b4}ata = read()\nprint(\u{3b4}ata.copy()) print(\u{3b4}ata.copy())\n"
        );
    }

    #[test]
    fn apply_edits_refuses_a_position_past_the_line() {
        let copy = |line, col| [Fix::Copy { line, col }];
        assert!(apply_edits(
            "a
",
            &copy(1, 3)
        )
        .is_err());
        assert!(apply_edits(
            "a
",
            &copy(3, 1)
        )
        .is_err());
    }

    #[test]
    fn apply_edits_deletes_the_keyword_and_inserts_the_call() {
        let fixes = [
            Fix::Unconsume {
                line: 1,
                col: 9,
                len: 9,
            },
            Fix::Copy { line: 1, col: 21 },
        ];
        assert_eq!(
            apply_edits(
                "let a = consume  p.x
",
                &fixes
            )
            .unwrap(),
            "let a = p.x.copy()
"
        );
        assert!(apply_edits(
            "a
",
            &fixes[..1]
        )
        .is_err());
    }

    #[test]
    fn json_pretty_emits_json_escapes_not_rust_debug_escapes() {
        use vyrn_frontend::schema::Json;
        let doc = Json::Obj(vec![(
            "ke\u{1}y".to_string(),
            Json::Str("a\u{1}b\"c\\d\ne".to_string()),
        )]);
        let out = json_pretty(&doc, 0);
        assert!(out.contains("\\u0001"), "{out}");
        assert!(out.contains("\\\""), "{out}");
        assert!(out.contains("\\\\"), "{out}");
        assert!(out.contains("\\n"), "{out}");
        assert!(!out.contains("\\u{"), "{out}");
        assert_eq!(vyrn_frontend::schema::parse_json(&out).unwrap(), doc);
    }

    #[test]
    fn version_flag_counts_only_before_a_positional_argument() {
        let args = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert!(wants_version(&args(&["vyrn", "--version"])));
        assert!(wants_version(&args(&["vyrn", "-V"])));
        assert!(wants_version(&args(&[
            "vyrn",
            "--version",
            "run",
            "x.vyrn"
        ])));
        assert!(!wants_version(&args(&[
            "vyrn",
            "run",
            "app.vyrn",
            "--version"
        ])));
        assert!(!wants_version(&args(&["vyrn", "run", "app.vyrn", "-V"])));
        assert!(!wants_version(&args(&["vyrn", "app.vyrn", "--version"])));
    }

    #[test]
    fn dev_static_paths_cannot_escape_their_root() {
        let dir = std::env::temp_dir().join(format!("vyrn-dev-static-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("public")).unwrap();
        std::fs::write(dir.join("public/index.html"), b"<html>").unwrap();
        std::fs::write(dir.join("secret.txt"), b"s").unwrap();
        std::fs::write(dir.join("rt.js"), b"").unwrap();
        let assets = DevAssets {
            public_dir: dir.join("public"),
            web_dir: dir.to_string_lossy().into_owned(),
            wasm: dir.join("client.wasm"),
            live: std::sync::Arc::new(DevLive::new()),
        };
        let go = |p: &str| dev_static_path(p, &assets);
        assert_eq!(go("/"), Some(dir.join("public").join("index.html")));
        assert_eq!(go("/vyrn-runtime/rt.js"), Some(dir.join("rt.js")));
        for bad in [
            "/../secret.txt",
            "/..\\secret.txt",
            "/vyrn-runtime/../secret.txt",
            "/vyrn-runtime/..\\secret.txt",
        ] {
            assert_eq!(go(bad), None, "{bad}");
        }
        for bad in ["/C:/Windows/win.ini", "/vyrn-runtime/C:\\Windows\\win.ini"] {
            assert_eq!(go(bad), None, "{bad}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
