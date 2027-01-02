//! The harness the corpus tests share: where the examples are, how a backend process
//! runs (cwd, stdin and argv fixtures, fixed clock and seed), how output is normalized,
//! and which examples do not take part. One home keeps every test agreeing on what
//! "the same run" means.

#![allow(dead_code)] // each test binary uses a subset.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Examples expected to diverge, with the reason. Shrink it; never grow it silently.
pub const KNOWN_DIVERGENT: &[(&str, &str)] = &[];

/// Examples that are intentional compile errors: excluded from run-time parity and
/// asserted to fail `vyrn check` by [`expected_check_failures_do_fail`]. The third
/// field is a substring the diagnostic must contain.
pub const EXPECTED_CHECK_FAILURE: &[(&str, &str, &str)] = &[
    (
        "floatkey.vyrn",
        "float keys are refused by name — NaN != NaN breaks the          reflexivity a key needs",
        "holds a float",
    ),
    (
        "heapkey.vyrn",
        "a Map key is String, Int64, or a Hashable record or enum;          an Array key is none of these",
        "a record or enum with `impl Hashable`",
    ),
    (
        "nohashkey.vyrn",
        "a heapless user record keys a map only once it declares          `impl Hashable` — the refusal names the missing obligation",
        "once it declares the obligation",
    ),
    (
        "heapfieldkey.vyrn",
        "a key that owns heap is compared through its Eq impl, so a          record with a String field and no `impl Eq` keys no map",
        "which it lacks",
    ),
    (
        "blockvalarm.vyrn",
        "a match used as a value keeps single-expression arms; a          block arm exists only in statement position",
        "a block arm needs statement position",
    ),
    (
        "dropparam.vyrn",
        "`drop` on a bare type parameter would launder the record rule through          generic trampolines, and no instance check runs on a generic body",
        "is a type parameter",
    ),
    // One row per load-bearing assumption of the release-algorithm proofs: if
    // one compiles, a theorem's hypothesis is false.
    (
        "a1_afterjoin.vyrn",
        "A1's reach: a read AFTER the join of a conditional move (Theorem 4's          first case). The branch-disjoint read is accepted; this is not",
        "already consumed by",
    ),
    (
        "a2_capture.vyrn",
        "A2's capture clause: a closure over a `read` parameter (Lemma 3's          bracketing dies if this compiles)",
        "may not be captured by a closure",
    ),
    (
        "a2_capture_escape.vyrn",
        "A2, the escaping form: the capturing closure is returned",
        "may not be captured by a closure",
    ),
    (
        "a6_reassign.vyrn",
        "A6: parameters are not reassignable — borrows are path-invariant          because nothing can overwrite one",
        "cannot assign to",
    ),
    (
        "excl_alias.vyrn",
        "A7: a `modify` borrow is exclusive — one variable as `modify` and          `read` in one call is refused",
        "borrow is exclusive",
    ),
    (
        "validate_compile.vyrn",
        "compile-time rejection of a provably-invalid constant",
        "does not satisfy",
    ),
    (
        "polyrecursion.vyrn",
        "polymorphic recursion — a generic that calls itself with a bigger type has no \
         monomorphization fixed point (audit A5.2). `check` used to say `ok` and `build` \
         then ran forever printing nothing",
        "past the instantiation limit",
    ),
    (
        "protocol_overlap.vyrn",
        "two impls of one protocol for one type constructor",
        "collides with `impl<T> Show for Option<T>` (line",
    ),
    (
        "assoctype_unbound.vyrn",
        "an impl that omits an associated type the protocol declares, and one that \
         binds a name it does not",
        "does not bind the associated type `Output`",
    ),
    (
        "protocol_conformance.vyrn",
        "an impl whose methods do not have the signatures the protocol declared — a \
         wrong return type and a wrong parameter type",
        "it declares `fn area(self) -> Int64`, this provides `fn area(self) -> Bool`",
    ),
    (
        "protocol_incomplete.vyrn",
        "an impl missing a method its protocol declares — `vyrn check` \
         used to pass this and the mangled `Shape__Sq__name` surfaced at run time",
        "does not provide `fn name(self) -> String`",
    ),
    (
        "protocol_extra.vyrn",
        "an impl providing methods its protocol does not declare — a \
         typo beside the real method, and a plainly extra one; both used to compile \
         into a mangled symbol nothing could ever dispatch to",
        "provides `fn aera(self) -> Int64`, which protocol `Shape` does not declare",
    ),
    (
        "stream_abandoned.vyrn",
        "a `Stream` acquired and abandoned — the `trpc#6193` shape",
        "`events` is a `Stream<Int64>` and is never disposed",
    ),
    (
        "stream_combinator_abandoned.vyrn",
        "an abandoned std/stream combinator result — the obligation \
         must not launder through `map`",
        "`mapped` is a `Stream` and is never disposed",
    ),
    (
        "streammove_after.vyrn",
        "an array read after `fromArray` took it — the frame used to \
         release a buffer the stream had already freed, and the native binary \
         corrupted its heap",
        "`xs` was moved here into `fromArray(..)`",
    ),
    (
        "mapkeyborrowed.vyrn",
        "a borrowed array element handed to `m[k] = v` — the map takes the key, so the \
         array and the map both released one buffer and the native binary exited 127; \
         the map LITERAL refused the same borrow all along, which made it one fact with \
         two verdicts. mapkeyowned.vyrn is the shape that runs",
        "`ks[i]` may not be stored into `m`",
    ),
    (
        "consume_borrowed.vyrn",
        "a `read` parameter handed to a `consume` parameter — the frame gave away \
         what it does not own, and the native binary exited 0xC0000374",
        "`ys` may not be passed to a `consume` parameter via `take(..)`",
    ),
    (
        "region_consume.vyrn",
        "a value a `region` allocated, handed to a `consume` parameter — \
         the escape guard watched named stores, so `kept.push(s)` inside the region was \
         refused and `keep(s)`, which stores one frame down, was not; the native binary \
         printed freed memory that changed from run to run",
        "cannot hand a heap value to argument 1 of `keep`, which is `consume`, inside a \
         `region`",
    ),
    (
        "task_abandoned.vyrn",
        "a `Task` acquired and abandoned, one joined twice, and one discharged on a \
         single branch — the three refusals a `Stream` gets, over the \
         type that leaks an operating-system handle rather than bytes",
        "`t` is a `Task` and is never disposed",
    ),
    (
        "mustuse_abandoned.vyrn",
        "a USER type's must-use obligation, abandoned — the same three \
         rejections `Stream` gets, reached through `impl MustUse for Txn` and naming \
         the user's type",
        "`a` is a `Txn` and is never disposed",
    ),
    (
        "gentablefail.vyrn",
        "a GENERATOR's own error, at the line and column of the input file it read \
         — the rule is `lib/gen_table.vyrn`'s, in Vyrn, and the compiler \
         knows nothing about tables",
        "data/dupe.tbl:4:1: column `id` is declared twice",
    ),
    (
        "loopalias.vyrn",
        "a join arm that hands out a name bound outside an enclosing loop \
         — the arm stands the outer name down \
         and the `let` owns the result, so the back edge freed one buffer once per \
         turn and the native binary exited 134 under `VYRN_LEAK_CHECK=1`",
        "may not be handed out of an arm inside a loop",
    ),
];

/// Examples whose behavior only a browser page provides: the `extern` `vyrn` import
/// namespace (`web/externdemo.html` runs it). Only the harnesses that drive an outside
/// tool skip these, because wasm2c and the `wasmtime` CLI do not know the namespace.
/// `tests/all/fixtures.rs` runs them: its embedded host answers with the canonical
/// `extern` trap. The build is pinned by its row in `tests/pins/wasm-sha256.tsv`.
pub const WASM_ONLY: &[(&str, &str)] = &[(
    "externdemo.vyrn",
    "calls `extern` fns; only the browser provides the `vyrn` namespace",
)];

/// Examples that end in a stack overflow. The engine raises it and Vyrn's hosts
/// hand it back to the module, but the `wasmtime` CLI words it itself, so
/// `tests/route.rs` compares these with `vyrn run` instead.
pub const ENGINE_TRAP: &[(&str, &str)] = &[("recdepth.vyrn", "recurses until the stack runs out")];

/// The examples that wait on a timer alone, by name: each imports `std/task`. A timer is
/// the one wait the browser's shim supplies, so `tests/all/wasmabi.rs` runs these there.
pub fn waiting() -> Vec<String> {
    let mut out: Vec<String> = (std::fs::read_dir(examples_dir()).expect("read examples/"))
        .map(|e| e.expect("an examples/ entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .filter(|p| std::fs::read_to_string(p).is_ok_and(|s| s.contains("from \"std/task\"")))
        .map(|p| {
            p.file_name()
                .expect("a file")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    out.sort();
    out
}

/// Project entries under `examples/*/` that their artifact's floor refuses,
/// with text the refusal must contain. `tests/all/floor.rs` asserts each; the corpus
/// harnesses that walk project entries skip them.
pub const EXPECTED_PROJECT_CHECK_FAILURE: &[(&str, &str, &str)] = &[
    (
        "leak/client/boot.vyrn",
        "the browser artifact reaches a file reader three          hops away, and the chain is the diagnostic",
        "`readFile` needs `fs`; target `browser` has no filesystem",
    ),
    (
        "listing/client/boot.vyrn",
        "a browser artifact that lists a directory degrades          to the canonical `Err` on a page, so the floor's `fs` row carries `listDir`",
        "`listDir` needs `fs`; target `browser` has no filesystem",
    ),
];

/// Returns the one function in `src`'s module whose body contains `marker`, as WAT
/// (`vyrn emit-wat`). The module has no name section, so a function is found by
/// content. `wasmprinter` opens each `(func` at two spaces and closes it at the same
/// column, which makes the slice exact. A marker in two functions or none fails.
pub fn wat_func_containing(dir: &Path, name: &str, src: &str, marker: &str) -> String {
    let file = dir.join(format!("{name}.vyrn"));
    std::fs::write(&file, src).unwrap();
    let out = vyrn()
        .arg("emit-wat")
        .arg(&file)
        .output()
        .expect("vyrn emit-wat");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    let wat = norm(&out.stdout);
    let bodies: Vec<&str> = wat
        .split("\n  (func ")
        .skip(1)
        .map(|f| &f[..f.find("\n  )").expect("unterminated function")])
        .filter(|f| f.contains(marker))
        .collect();
    assert_eq!(
        bodies.len(),
        1,
        "expected exactly one function containing `{marker}`, found {}",
        bodies.len()
    );
    bodies[0].to_string()
}

/// Returns the whole module as WAT.
pub fn wat_of(dir: &Path, name: &str, src: &str) -> String {
    let file = dir.join(format!("{name}.vyrn"));
    std::fs::write(&file, src).unwrap();
    let out = vyrn()
        .arg("emit-wat")
        .arg(&file)
        .output()
        .expect("vyrn emit-wat");
    assert!(out.status.success(), "{}", norm(&out.stderr));
    norm(&out.stdout)
}

/// Every `.vyrn` file under `dir`, recursively, but a build's `target/`.
pub fn roots_in(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).expect("a corpus directory reads") {
        let p = e.expect("an entry reads").path();
        if p.is_dir() && !p.ends_with("target") {
            roots_in(&p, out);
        } else if p.extension().is_some_and(|x| x == "vyrn") {
            out.push(p);
        }
    }
}

/// Copies the directory `from` and all it holds to `to`.
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create");
    for e in std::fs::read_dir(from)
        .expect("the directory reads")
        .flatten()
    {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        match e.file_type().expect("type").is_dir() {
            true => copy_dir(&src, &dst),
            false => {
                std::fs::copy(&src, &dst).expect("copy");
            }
        }
    }
}

/// The options and resolver `vyrn` loads `root` with: the std root and the
/// nearest manifest's keys.
pub fn cli_load(root: &str) -> vyrn_frontend::loader::LoadOptions {
    let mut opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../std")
                .to_string_lossy()
                .replace('\\', "/"),
        ),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let dir = Path::new(root).parent().expect("a file has a directory");
    vyrn_lower::read_documents();
    if let Some(m) = vyrn_frontend::manifest::find(dir).expect("the manifest parses") {
        m.load_options(&mut opts);
    }
    opts
}

pub fn examples_dir() -> PathBuf {
    // vyrn-cli/ -> compiler/ -> repo root -> examples/
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .canonicalize()
        .unwrap()
}

/// The build directories in generator cache `cache`: those that hold
/// `manifest::BUILD_MARK`. None before a run writes one.
pub fn build_caches(cache: &Path) -> Vec<PathBuf> {
    (std::fs::read_dir(cache).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.join(vyrn_frontend::manifest::BUILD_MARK).is_file())
        .collect()
}

/// The one build directory a run left in `cache`: every run of one test uses
/// one binary.
pub fn build_cache(cache: &Path) -> PathBuf {
    let dirs = build_caches(cache);
    assert_eq!(dirs.len(), 1, "one build directory in {}", cache.display());
    dirs[0].clone()
}

/// The `vyrn` binary, saving and reading `--profile` counts in a directory of this process.
/// The machine-wide directory is keyed by a root's path, so a suite that profiles a corpus root
/// would change what `why --cost` prints on that root in a suite running beside it.
pub fn vyrn() -> Command {
    static PROFILES: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let dir = PROFILES.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("vyrn-profiles-{}", std::process::id()));
        // Pids are reused: an earlier process's profile here would read as this one's.
        let _ = std::fs::remove_dir_all(&dir);
        dir
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vyrn"));
    cmd.env("VYRN_PROFILE_DIR", dir);
    cmd
}

/// The line of `file`, counted from 1, that alone holds `text`.
pub fn line_of(file: &std::path::Path, text: &str) -> usize {
    let src = std::fs::read_to_string(file).expect("the file reads");
    let mut at = (src.lines().enumerate()).filter(|(_, l)| l.contains(text));
    let line = at.next().expect("a line holds the text").0 + 1;
    assert!(at.next().is_none(), "one line holds `{text}`");
    line
}

/// Returns a scratch directory unique to this process and call, removed when the test
/// passes. Concurrent runs must not share artifacts, or one reports a divergence the
/// other produced.
pub fn scratch(tag: &str) -> Scratch {
    // Keeps two calls with one tag in one run apart.
    static NTH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let nth = NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("vyrn-{tag}-{}-{nth}", std::process::id()));
    // Pids are reused: a stale `.exe` here would pass for this run's build.
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create scratch dir");
    Scratch(path)
}

/// The directory [`scratch`] hands out; derefs to a `Path`.
pub struct Scratch(PathBuf);

impl std::ops::Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// So a guard passes where an argument or a variable takes a path: `.arg(&dir)`.
impl AsRef<std::ffi::OsStr> for Scratch {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.0.as_os_str()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failing test keeps its artifacts as evidence.
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Describes where two engines' output for one stream first differs: the line, the
/// two lines and their context. `None` only when the bytes are equal. A difference
/// the line view cannot show (a trailing newline, a CR) is reported by byte offset.
pub fn first_diff(stream: &str, a_name: &str, a: &str, b_name: &str, b: &str) -> Option<String> {
    if a == b {
        return None;
    }
    let (al, bl): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let counts = format!("({a_name} {} lines, {b_name} {} lines)", al.len(), bl.len());
    let n = (0..al.len().max(bl.len())).find(|&i| al.get(i) != bl.get(i));
    let Some(n) = n else {
        // The lines are equal and the bytes are not: a trailing newline, or a CR
        // `lines()` stripped.
        let at = a.bytes().zip(b.bytes()).position(|(x, y)| x != y);
        let at = at.unwrap_or(a.len().min(b.len()));
        // The byte itself, not a slice from `at`: an offset inside a multi-byte
        // character is not a `str` boundary, and this has to print either way.
        let byte = |s: &str| match s.as_bytes().get(at) {
            Some(x) => format!("{x:#04x}"),
            None => "<end of output>".to_string(),
        };
        return Some(format!(
            "  {stream}: the {} lines are equal, the bytes are not — first differs at byte {at} {counts}\n    \
             {a_name}: {}\n    {b_name}: {}\n",
            al.len(),
            byte(a),
            byte(b),
        ));
    };
    let missing = "<no such line>";
    let mut out = format!("  {stream}: first differs at line {} {counts}\n", n + 1);
    // Lines before `n` are equal in both, so they print once.
    for i in n.saturating_sub(2)..n {
        out.push_str(&format!("     same {:>5} | {}\n", i + 1, al[i]));
    }
    // After the divergence each engine prints its own next lines.
    for (who, lines) in [(a_name, &al), (b_name, &bl)] {
        for i in n..(n + 3).min(lines.len().max(n + 1)) {
            out.push_str(&format!(
                "  {who:>7} {:>5} | {}\n",
                i + 1,
                lines.get(i).unwrap_or(&missing)
            ));
        }
    }
    Some(out)
}

pub fn norm(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// The std functions [`with_imports`] imports, by module.
const STD_IMPORTS: &[(&str, &[&str])] = &[
    ("std/io", &["print", "readLine", "writeStdout"]),
    ("std/env", &["args"]),
    ("std/assert", &["panic", "assert", "assertEq"]),
    (
        "std/files",
        &[
            "readFile",
            "readFileBytes",
            "writeFile",
            "renameFile",
            "fsyncFile",
            "listDir",
        ],
    ),
];

/// `src` with one import from each module of [`STD_IMPORTS`] of the functions
/// it calls, after its last line. For a program a test assembles from pieces,
/// some of which import these already: each such import line is blanked, so
/// no line a test names moves.
#[allow(dead_code)]
pub fn with_imports(src: &str) -> String {
    let ours = |l: &str| {
        let l = l.trim();
        l.starts_with("import {")
            && (STD_IMPORTS.iter()).any(|(m, _)| l.ends_with(&format!("from \"{m}\"")))
    };
    let held: Vec<&str> = src.lines().filter(|l| ours(l)).map(str::trim).collect();
    let once = (held.iter()).all(|l| held.iter().filter(|m| *m == l).count() == 1);
    let names = || STD_IMPORTS.iter().flat_map(|(_, ns)| ns.iter());
    if once
        && names().all(|n| {
            !src.contains(&format!("{n}(")) || src.lines().any(|l| ours(l) && l.contains(*n))
        })
    {
        return src.to_string();
    }
    let mut out: String = (src.split('\n'))
        .map(|l| if ours(l) { "" } else { l })
        .collect::<Vec<_>>()
        .join("\n");
    let calls = |n: &str| out.contains(&format!("{n}("));
    let mut tail = String::new();
    for (module, ns) in STD_IMPORTS {
        let held: Vec<&str> = ns.iter().copied().filter(|n| calls(n)).collect();
        if !held.is_empty() {
            tail.push_str(&format!(
                "import {{ {} }} from \"{module}\"\n",
                held.join(", ")
            ));
        }
    }
    if !tail.is_empty() {
        out.push_str(if out.ends_with('\n') { "" } else { "\n" });
        out.push_str(&tail);
    }
    out
}

/// Returns a run's stderr without compile-time warnings. `vyrn run`
/// compiles in the same process, so its warnings share the program's stream; the
/// native and wasm columns run a built artifact and never warn. A compile error never
/// reaches a comparison, and a runtime trap is program output.
pub fn runtime_err(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut in_warning = false;
    for line in norm(bytes).split_inclusive('\n') {
        if line.contains(": warning: ") {
            in_warning = true;
            continue;
        }
        // A warning's `  note:` continuation belongs to it.
        if in_warning && line.starts_with("  note: ") {
            continue;
        }
        in_warning = false;
        out.push_str(line);
    }
    out
}

/// The clock and seed every backend gets, so a time or random example stays
/// byte-identical: `now()` returns these epoch milliseconds (2023-11-14T22:13:20Z)
/// and `randomSeed()` this seed.
pub const FIXED_TIME: &str = "1700000000000";
pub const FIXED_SEED: &str = "424242";

/// Runs `cmd` in `dir` with stdin from `stdin_fixture` when it exists, else closed so a
/// `readLine()` example cannot hang, and with the fixed clock and seed.
pub fn run_io(mut cmd: Command, dir: &Path, stdin_fixture: &Path) -> std::process::Output {
    cmd.current_dir(dir);
    cmd.env("VYRN_FIXED_TIME", FIXED_TIME);
    cmd.env("VYRN_FIXED_SEED", FIXED_SEED);
    if stdin_fixture.exists() {
        cmd.stdin(std::fs::File::open(stdin_fixture).expect("open stdin fixture"));
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.output().expect("run backend")
}

/// Reads an example's program arguments: one token per line, so a token may
/// hold spaces. Every route gets the same argv; no fixture means none.
pub fn read_args(args_fixture: &Path) -> Vec<String> {
    if !args_fixture.exists() {
        return Vec::new();
    }
    let text = std::fs::read_to_string(args_fixture).expect("read args fixture");
    text.lines().map(|l| l.to_string()).collect()
}

/// Returns a `wasmtime` to run a module under, the only tool the wasm column needs.
/// The resolver chooses it: `$VYRN_WASMTIME`, then the pin in the root
/// `vyrn.von`, then the `tools/` walk.
pub fn wasmtime() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = vyrn_codegen::toolchain::find_wasmtime_from(&root);
    require_tools("wasmtime", "VYRN_WASMTIME", found)
}

/// The Node binary (`VYRN_NODE`, default `node`), which runs `web/wasi-min.js`.
pub fn node() -> Option<PathBuf> {
    let node = std::env::var("VYRN_NODE").unwrap_or_else(|_| "node".into());
    let found = Command::new(&node)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|_| PathBuf::from(&node));
    require_tools("node", "VYRN_NODE", found)
}

/// Turns a missing tool from a skip into a failure when `VYRN_REQUIRE_TOOLS` is set.
/// `vyrn-codegen/tests/` shares the one statement.
pub use vyrn_codegen::toolchain::require_tools;

/// Whether `VYRN_PIN=write` asks every pin to rewrite its file instead of
/// asserting it. Panics on any other value, so a typo cannot pass as a check.
pub fn pin_write() -> bool {
    let mode = std::env::var("VYRN_PIN").unwrap_or_default();
    assert!(
        matches!(mode.as_str(), "" | "write"),
        "VYRN_PIN must be unset or `write`, not {mode:?}"
    );
    mode == "write"
}

/// Holds a census table equal to `tests/pins/<name>.tsv`: `header`, then one
/// tab-separated line per row. Under `VYRN_PIN=write` it writes the file.
///
/// A pin is data a gate writes, so a rebase never merges one by hand:
/// `.gitattributes` keeps either side, this names the stale line, and the
/// write mode fixes it.
pub fn pin(name: &str, header: &str, rows: impl IntoIterator<Item = String>) {
    let mut got = format!("{header}\n");
    for row in rows {
        got.push_str(&row);
        got.push('\n');
    }
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/pins")
        .join(format!("{name}.tsv"));
    if pin_write() {
        std::fs::write(&file, &got).expect("write the pin");
        return;
    }
    let want = std::fs::read_to_string(&file).unwrap_or_default();
    if let Some(diff) = first_diff(name, "pinned", &want, "counted", &got) {
        panic!("tests/pins/{name}.tsv has moved; rewrite it with VYRN_PIN=write\n{diff}");
    }
}

/// Holds `failures`, one `id -> kind` each, to the known list
/// `tests/pins/<pin>`, one `id<TAB>kind` row each, which only shrinks.
/// Returns the failures the list does not name and prints the rows that no
/// longer fail. Under `VYRN_PIN=write` it deletes those rows instead and
/// returns none; it refuses to add a row, except to an empty list.
pub fn known_ratchet(
    pin: &str,
    failures: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/pins")
        .join(pin);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let row = |l: &str| {
        let (id, kind) = l.split_once('\t').expect("a known row is `id<TAB>kind`");
        (id.to_string(), kind.to_string())
    };
    let rows = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    let known: std::collections::BTreeMap<String, String> = rows.map(row).collect();
    let alive = |(id, k): &(String, String)| failures.get(id) == Some(k);
    let fresh: Vec<(String, String)> = (failures.iter())
        .map(|(id, k)| (id.clone(), k.clone()))
        .filter(|(id, k)| known.get(id) != Some(k))
        .collect();
    let stale: Vec<&String> = known
        .keys()
        .filter(|id| !failures.contains_key(*id))
        .collect();
    let listed = |rows: &[(String, String)]| {
        rows.iter()
            .map(|(id, k)| format!("{id}\t{k}\n"))
            .collect::<String>()
    };
    if pin_write() {
        assert!(
            fresh.is_empty() || known.is_empty(),
            "the known list only shrinks; grow it by hand, with a reason:\n{}",
            listed(&fresh)
        );
        let mut keep: Vec<String> = (text.lines())
            .filter(|l| l.starts_with('#') || (!l.trim().is_empty() && alive(&row(l))))
            .map(|l| format!("{l}\n"))
            .collect();
        if known.is_empty() {
            keep.push(listed(&fresh));
        }
        std::fs::write(&path, keep.concat()).expect("write the known list");
        return Vec::new();
    }
    if !stale.is_empty() {
        eprintln!(
            "ratchet: {} known row(s) no longer fail; delete them with VYRN_PIN=write:",
            stale.len()
        );
        for s in &stale {
            eprintln!("  {s}");
        }
    }
    fresh
}

/// A pin row: `label`, then each count, tab-separated.
pub fn pin_row(label: &str, counts: &[usize]) -> String {
    let cells: Vec<String> = counts.iter().map(|n| n.to_string()).collect();
    format!("{label}\t{}", cells.join("\t"))
}

/// Returns a census's sections of `file` as `(index, first line, last line)`,
/// one-based and inclusive, one per anchor in order.
///
/// An anchor names an item by its head: `fn name`, `struct Name`, `impl Parser`,
/// `crate::m!`. It matches the first line after the previous anchor's that starts
/// with it, with whitespace runs collapsed and visibility ignored, so a changed
/// signature leaves the table alone. A section runs from its anchor's doc comment
/// and attributes to the line before the next section's; an anchor that is itself
/// a comment starts at that comment. Panics on an anchor no later line matches and
/// on an empty section, so the sections tile the file.
pub fn census_spans<'a>(
    file: &str,
    lines: &[String],
    anchors: impl IntoIterator<Item = &'a str>,
) -> Vec<(usize, usize, usize)> {
    fn head(l: &str) -> String {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        let rest = l.strip_prefix("pub ").or_else(|| {
            l.strip_prefix("pub(")
                .and_then(|r| r.split_once(") ").map(|(_, r)| r))
        });
        rest.map_or(l.clone(), str::to_string)
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let heads: Vec<String> = lines.iter().map(|l| head(l)).collect();
    let mut starts = Vec::new();
    let mut from = 0;
    for at in anchors {
        let want = head(at);
        let hit = (from..lines.len())
            .find(|&i| {
                heads[i]
                    .strip_prefix(want.as_str())
                    .is_some_and(|rest| !(rest.starts_with(ident) && want.ends_with(ident)))
            })
            .unwrap_or_else(|| {
                panic!("the census anchor `{at}` names no line of {file} after the one before it")
            });
        let mut start = hit;
        if !want.starts_with("//") {
            while start > 0 {
                let t = lines[start - 1].trim_start();
                if !(t.starts_with("//") || t.starts_with("#[")) {
                    break;
                }
                start -= 1;
            }
        }
        starts.push((at, start));
        from = hit + 1;
    }
    let mut out = Vec::new();
    for i in 0..starts.len() {
        let first = if i == 0 { 0 } else { starts[i].1 };
        let last = starts.get(i + 1).map_or(lines.len(), |s| s.1);
        assert!(
            first < last,
            "census section `{}` of {file} is empty",
            starts[i].0
        );
        out.push((i, first + 1, last));
    }
    out
}

/// Runs `vyrn args` in `cwd` on one thread with the allocation counter armed and
/// returns its table as `(phase, allocations, bytes requested, rows visited)`, in the table's
/// order. Needs a binary built with `--features allocs`. `cache` is the generator cache: a
/// warm cache is the only state a run may start from, so callers run twice.
pub fn alloc_phases(args: &[&str], cwd: &Path, cache: &Path) -> Vec<(String, u64, u64, u64)> {
    let out = vyrn()
        .args(args)
        .current_dir(cwd)
        .env("VYRN_BUILD_PROFILE", "allocs")
        .env("VYRN_THREADS", "1")
        .env("VYRN_GEN_CACHE_DIR", cache)
        .output()
        .expect("run vyrn");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "vyrn {args:?} failed:\n{err}");
    let (rows, table) = (err.split_once("rows phase"))
        .and_then(|(_, t)| t.split_once("alloc phase"))
        .unwrap_or_else(|| panic!("vyrn {args:?} printed no allocation table:\n{err}"));
    // A row's numbers are its last `k` cells: phase names hold spaces.
    let cells = |line: &str, k: usize| -> Option<(String, Vec<u64>)> {
        let cells: Vec<&str> = line.split_whitespace().collect();
        let n = cells.len().checked_sub(k).filter(|&n| n > 0)?;
        let nums = cells[n..]
            .iter()
            .map(|c| c.parse().ok())
            .collect::<Option<_>>()?;
        Some((cells[..n].join(" "), nums))
    };
    let visited: Vec<_> = rows.lines().skip(1).filter_map(|l| cells(l, 1)).collect();
    table
        .lines()
        .skip(1)
        .filter_map(|l| cells(l, 4))
        .map(|(phase, n)| {
            // `reallocs` and `frees` sit between the count and the bytes.
            let rows = visited.iter().find(|v| v.0 == phase).map_or(0, |v| v.1[0]);
            (phase, n[0], n[3], rows)
        })
        .collect()
}

/// A watchdog that ends the process when the test that holds it still runs after its
/// time, so a hang fails in seconds and not at the harness's limit. Dropping it, as the
/// test ends, disarms it.
#[must_use = "the watchdog is disarmed when this is dropped"]
pub struct Deadline(std::sync::mpsc::Sender<()>);

/// Arms a [`Deadline`] of `secs` seconds for `test`.
pub fn deadline(test: &'static str, secs: u64) -> Deadline {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let wait = std::time::Duration::from_secs(secs);
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(wait) {
            eprintln!("{test}: still running after {secs} s");
            std::process::exit(101);
        }
    });
    Deadline(tx)
}

/// Every std module under the std directory `std`, its folders included, in the order of
/// the paths.
pub fn std_files(std: &Path) -> Vec<PathBuf> {
    let modules = vyrn_frontend::laws::std_modules(std).expect("read std");
    modules.into_iter().map(|(_, path)| path).collect()
}

/// Holds `main.vyrn` in `dir` to print `before` and then end with an error that has `says` in it,
/// under `vyrn run` and as a binary. Returns the two errors.
#[allow(dead_code)]
pub fn ends(dir: &Path, says: &str) -> [String; 2] {
    let of = |how: &str, out: Output| {
        let said = norm(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{how}:\n{said}");
        assert_eq!(norm(&out.stdout), "before\n", "{how}:\n{said}");
        let right = said.starts_with("error: ") && said.contains(says);
        assert!(right, "{how}:\n{said}");
        said
    };
    let exe = dir.join("main.exe");
    let run = |args: &[&str]| {
        let out = vyrn().args(args).current_dir(dir).output();
        out.expect("run vyrn")
    };
    let ran = run(&["run", "main.vyrn"]);
    let built = run(&["build", "main.vyrn", "-o", "main.exe"]);
    assert!(built.status.success(), "{}", norm(&built.stderr));
    let built = Command::new(&exe).output().expect("run the binary");
    [of("run", ran), of("build", built)]
}
