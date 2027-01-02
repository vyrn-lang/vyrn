//! `vyrn check` reads std's stored rows (`vyrn_lower::stdrows`), closed
//! entries (`loader::read_closed`) and interfaces (`loader::interface_parse`).
//! These pin that a stale or damaged entry is refused and written again, that
//! `VYRN_NO_GEN_CACHE` reads and writes none, with the same verdicts, and
//! which std bodies naming module state a warm check gives.

use crate::common;

use std::path::{Path, PathBuf};

use common::{scratch, vyrn};

/// A program whose acceptance reads a std row: `sleep` waits only by its
/// frames, and an `await` before a call that does not wait is refused.
const ROOT: &str = "import { Duration } from \"std/time/duration\"\nimport { sleep } from \"std/task\"\n\
                    fn nap() {\n    await sleep(Duration.millis(5))\n}\n\
                    fn main() -> Int64 {\n    await nap()\n    print(String.join([\"a\"], \",\"))\n    return 0\n}\nimport { print } from \"std/io\"\n";

/// A copy of std, a cache directory and the root, under one scratch directory.
struct Tree {
    std: PathBuf,
    cache: PathBuf,
    root: PathBuf,
    _dir: common::Scratch,
}

fn tree(tag: &str) -> Tree {
    tree_of(tag, ROOT)
}

fn tree_of(tag: &str, root_text: &str) -> Tree {
    let dir = scratch(tag);
    let std = dir.join("std");
    common::copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std"),
        &std,
    );
    let root = dir.join("main.vyrn");
    std::fs::write(&root, common::with_imports(&root_text)).expect("write root");
    Tree {
        std,
        cache: dir.join("cache"),
        root,
        _dir: dir,
    }
}

impl Tree {
    /// `vyrn check` of the root: its exit code and standard error, the scratch
    /// path left out.
    fn check(&self, no_cache: bool) -> (Option<i32>, String) {
        self.check_of(&self.root, no_cache)
    }

    /// [`Tree::check`] of the program at `root`.
    fn check_of(&self, root: &Path, no_cache: bool) -> (Option<i32>, String) {
        let mut cmd = vyrn();
        cmd.arg("check")
            .arg(root)
            .env("VYRN_STD", &self.std)
            .env("VYRN_GEN_CACHE_DIR", &self.cache);
        if no_cache {
            cmd.env("VYRN_NO_GEN_CACHE", "1");
        }
        let out = cmd.output().expect("vyrn check");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        )
    }

    /// `vyrn build` of the root to wasm: its exit code and standard error.
    fn build(&self) -> (Option<i32>, String) {
        let out = vyrn()
            .arg("build")
            .arg(&self.root)
            .arg("-o")
            .arg(self.root.with_extension("wasm"))
            .args(["--target", "wasm"])
            .env("VYRN_STD", &self.std)
            .env("VYRN_GEN_CACHE_DIR", &self.cache)
            .output()
            .expect("vyrn build");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        )
    }

    /// `vyrn emit-lowered` of the root, a host that builds every body: its
    /// exit code and standard error.
    fn report(&self) -> (Option<i32>, String) {
        let out = vyrn()
            .arg("emit-lowered")
            .arg(&self.root)
            .env("VYRN_STD", &self.std)
            .env("VYRN_GEN_CACHE_DIR", &self.cache)
            .output()
            .expect("vyrn emit-lowered");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
        )
    }

    /// The path of this tree's stored entry `name`.
    fn entry(&self, name: &str) -> PathBuf {
        common::build_cache(&self.cache).join(name)
    }

    /// Each stored entry's name and text whose name starts with `kind`.
    fn entries(&self, kind: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = (common::build_caches(&self.cache).iter())
            .flat_map(|build| std::fs::read_dir(build).into_iter().flatten().flatten())
            .filter(|e| e.file_name().to_string_lossy().starts_with(kind))
            .filter(|e| e.file_name() != vyrn_frontend::manifest::BUILD_MARK)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                Some((name, std::fs::read_to_string(e.path()).ok()?))
            })
            .collect();
        out.sort();
        out
    }
}

/// A default in a std function reaches the functions it names, which no other text of the
/// program does: with no entry, by the entries, with no cache, and in a build.
#[test]
fn a_std_functions_default_reaches_what_it_names() {
    let root = "import { scaled } from \"std/math\"\n\
                fn main() -> Int64 {\n    return scaled(3) + scaled(1, 2)\n}\n";
    let t = tree_of("std-default", root);
    let math = t.std.join("math.vyrn");
    let text = std::fs::read_to_string(&math).expect("read std/math");
    let more = "\nfn stepOf(n: Int64) -> Int64 {\n    return n + 1\n}\n\n\
                /// `n` by a step.\nexport fn scaled(\n    n: Int64,\n    \
                by: Int64 = stepOf(n),\n) -> Int64 {\n    return n * by\n}\n";
    std::fs::write(&math, text + more).expect("write std/math");
    for no_cache in [false, false, true] {
        assert_eq!(t.check(no_cache), (Some(0), String::new()));
    }
    assert_eq!(t.build().0, Some(0));
}

#[test]
fn an_entry_whose_import_changed_is_written_again() {
    let t = tree("stdrows-stale");
    let first = t.check(false);
    assert_eq!(first.0, Some(0), "{}", first.1);
    let before = t.entries("rows-");
    assert!(!before.is_empty(), "the check wrote no entry");
    // `std/strings` imports `std/text`, so its entry records that file.
    let edited = t.std.join("text.vyrn");
    let text = std::fs::read_to_string(&edited).expect("read text");
    std::fs::write(&edited, format!("{text}\n// an edit\n")).expect("edit text");
    assert_eq!(t.check(false), first, "the verdict moved with the entry");
    let after = t.entries("rows-");
    let rewritten = (before.iter())
        .filter(|(n, text)| after.iter().any(|(m, t2)| m == n && t2 != text))
        .count();
    assert!(
        rewritten > 0,
        "no entry that records std/text was written again"
    );
}

#[test]
fn a_changed_std_byte_misses_its_entry_and_the_verdict_holds() {
    let t = tree("stdrows-byte");
    let first = t.check(false);
    assert_eq!(first.0, Some(0), "{}", first.1);
    let before = t.entries("rows-");
    // The root's `sleep` is given: its row comes from `std/task`'s entry.
    let task = t.std.join("task.vyrn");
    let text = std::fs::read_to_string(&task).expect("read task");
    std::fs::write(&task, format!("{text}\n// an edit\n")).expect("edit task");
    assert_eq!(t.check(false), first, "the verdict moved with the edit");
    let after = t.entries("rows-");
    assert!(
        after.iter().any(|e| !before.contains(e)),
        "no entry was written for the edited std/task"
    );
}

/// The entries damaged are those that name `sleep`, `std/task`'s among them,
/// which the root's `sleep` reads: a warm check reads only the entries of
/// modules the root reaches, and an own load may have written others.
#[test]
fn a_damaged_entry_reads_as_a_miss_and_is_written_again() {
    let t = tree("stdrows-damaged");
    let first = t.check(false);
    for (kind, task) in [("rows-", "\u{5}sleep"), ("interface-", " sleep\n")] {
        let names: Vec<String> = (t.entries(kind).into_iter())
            .filter(|(_, text)| text.contains(task))
            .map(|(name, _)| name)
            .collect();
        assert!(!names.is_empty(), "no {kind} entry names sleep");
        for name in &names {
            std::fs::write(t.entry(name), "interface1 0000\n1\n").expect("damage");
        }
        // It holds the interfaces once more, and would answer for the damaged files.
        std::fs::remove_file(t.entry("pack-interfaces")).expect("remove");
        assert_eq!(t.check(false), first);
        let again = (names.iter())
            .filter(|name| std::fs::read_to_string(t.entry(name)).expect("read").len() > 32)
            .count();
        assert!(again > 0, "no damaged {kind} entry was written again");
    }
    // The file that holds every interface, with one of them changed in place.
    let pack = t.entry("pack-interfaces");
    let text = std::fs::read_to_string(&pack).expect("read");
    std::fs::write(&pack, text.replace(" sleep\n", " sloop\n")).expect("damage");
    assert_eq!(t.check(false), first);
    let again = std::fs::read_to_string(&pack).expect("read");
    assert_eq!(text.len(), again.len());
    assert!(again.contains(" sleep\n") && !again.contains(" sloop\n"));
}

#[test]
fn no_gen_cache_reads_and_writes_no_entry_and_the_verdict_holds() {
    let t = tree("stdrows-off");
    let off = t.check(true);
    assert!(t.entries("").is_empty(), "VYRN_NO_GEN_CACHE wrote an entry");
    let on = t.check(false);
    assert_eq!(off, on);
    let (name, _) = t.entries("rows-").into_iter().next().expect("an entry");
    std::fs::write(t.entry(&name), "damaged").expect("damage");
    assert_eq!(t.check(true), on);
    let text = std::fs::read_to_string(t.entry(&name)).expect("read");
    assert_eq!(
        text, "damaged",
        "VYRN_NO_GEN_CACHE read and wrote the entry"
    );
}

/// An entry's body with each input's settled stamp left out: a stamp moves
/// with the clock, so two fills of one tree agree on every other byte.
fn unstamped(text: &str) -> String {
    let mut lines = text.lines().skip(1);
    let inputs: usize = (lines.next())
        .and_then(|n| n.parse().ok())
        .expect("an input count");
    let mut out = vec![inputs.to_string()];
    for l in lines.by_ref().take(inputs) {
        out.push(l.split('\t').take(2).collect::<Vec<_>>().join("\t"));
    }
    out.extend(lines.map(str::to_string));
    out.join("\n")
}

/// One cold fill runs `std/strings`' own load first, the other `std/json`'s,
/// so each writes `std/text` under another stack of writers. The entries they
/// share agree byte for byte: an entry is a function of its key.
#[test]
fn a_cold_fill_writes_each_entry_alike_in_any_order() {
    let strings_first = "fn main() -> Int64 {\n    print(String.join([\"a\"], \",\"))\n    print(\"\\{1.5}\")\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let json_first = "import { Json, emit, JNull } from \"std/json\"\n\
                      fn main() -> Int64 {\n    print(emit(JNull))\n    print(String.join([\"a\"], \",\"))\n    return 0\n}\nimport { print } from \"std/io\"\n";
    let a = tree_of("stdrows-order-a", strings_first);
    let mut b = tree_of("stdrows-order-b", json_first);
    b.std = a.std.clone();
    // `std/arrays` loads `std/strings`, so a call of it in `std/json` writes the entry of
    // `std/strings` while that of `std/arrays` is being written.
    let json = a.std.join("json.vyrn");
    let sorts = "\nfn sorted(xs: Array<Int64>) -> Array<Int64> {\n    return xs.sortWith((a, b) -> a - b)\n}\n";
    let text = std::fs::read_to_string(&json).unwrap() + sorts;
    std::fs::write(&json, text).unwrap();
    for t in [&a, &b] {
        let out = t.check(false);
        assert_eq!(out.0, Some(0), "{}", out.1);
    }
    let (a, b) = (a.entries("rows-"), b.entries("rows-"));
    let shared: Vec<_> = (a.iter())
        .filter_map(|(n, text)| Some((n, text, &b.iter().find(|(m, _)| m == n)?.1)))
        .collect();
    assert!(
        shared.len() >= 3,
        "the fills share {} entries",
        shared.len()
    );
    for (n, x, y) in shared {
        assert_eq!(unstamped(x), unstamped(y), "entry {n} differs");
    }
}

/// A std module with one body per kind of call a borrow of its module state
/// can be live across, and one that only reads immutable state.
const STATE_MODULE: &str = r#"let mut names: Array<String> = ["a", "b"]

let mut hooks: Array<fn() -> Unit> = []

let fixed: Array<String> = ["x", "y"]

export type Box = { n: Int64 }

export protocol Visit {
    fn visit(self) -> Int64
}

impl Visit for Box {
    fn visit(self) -> Int64 {
        return self.n
    }
}

export fn bump() {
    names.push("c")
}

export fn run(cb: fn() -> Unit) {
    cb()
}

export fn runAt(f: fn(Int64) -> Unit) {
    f(1)
}

fn nop() {
}

fn nopAt(x: Int64) {
}

fn helper(cb: fn() -> Unit) {
    cb()
}

fn idle<T>(x: T) -> Int64 {
    return 1
}

fn applyG<T>(x: T, f: fn(T) -> Unit) {
    f(x)
}

export fn walk(cb: fn() -> Unit) -> Int64 {
    let s = names[0]
    cb()
    return s.byteLength
}

export fn viaModify(xs: modify Array<String>, cb: fn() -> Unit) -> Int64 {
    let s = xs[0]
    cb()
    return s.byteLength
}

export fn viaOwn(cb: fn() -> Unit) -> Int64 {
    return viaModify(names, cb)
}

export fn viaHelper(cb: fn() -> Unit) -> Int64 {
    let s = names[0]
    helper(cb)
    return s.byteLength
}

export fn viaLocal(cb: fn() -> Unit) -> Int64 {
    run(cb)
    let g: fn() -> Unit = nop
    let s = names[0]
    g()
    return s.byteLength
}

export fn viaHooks(cb: consume fn() -> Unit) -> Int64 {
    hooks.push(cb)
    let s = names[0]
    let mut i = 0
    while i < hooks.length {
        let h = hooks[i]
        h()
        i = i + 1
    }
    return s.byteLength
}

export fn viaGenericFn(cb: fn() -> Unit) -> Int64 {
    let s = names[0]
    applyG(3, nopAt)
    return s.byteLength
}

export fn viaProto(cb: fn() -> Unit) -> Int64 {
    let b = Box { n: 2 }
    let s = names[0]
    let k = b.visit()
    return s.byteLength + k
}

export fn viaGeneric(cb: fn() -> Unit) -> Int64 {
    let s = names[0]
    let k = idle(3)
    return s.byteLength + k
}

export fn walkEnded(cb: fn() -> Unit) -> Int64 {
    let n = names[0].byteLength
    cb()
    return n
}

export fn scalarAcross(cb: fn() -> Unit) -> Int64 {
    let n = names.length
    cb()
    return n
}

export fn viaFixed(cb: fn() -> Unit) -> Int64 {
    let s = fixed[0]
    cb()
    return s.byteLength
}
"#;

/// A root that calls `std/sgstate`'s `entry` with a callback whose body is
/// `callback`. `runAt(hurt)` makes `hurt` a source of `fn(Int64) -> Unit`.
fn state_root(entry: &str, callback: &str) -> String {
    format!(
        "import {{ {entry}, bump, runAt }} from \"std/sgstate\"\n\n\
         fn quiet() {{\n    {callback}\n}}\n\n\
         fn hurt(x: Int64) {{\n    {callback}\n}}\n\n\
         fn main() -> Int64 {{\n    runAt(hurt)\n    return {entry}(quiet)\n}}\n"
    )
}

/// A tree whose std holds `std/sgstate`, rooted at `root_text`.
fn state_tree(tag: &str, root_text: &str) -> Tree {
    let t = tree_of(tag, root_text);
    std::fs::write(t.std.join("sgstate.vyrn"), STATE_MODULE).expect("write sgstate");
    t
}

/// `t`'s root under `vyrn check` cold, warm and under `VYRN_NO_GEN_CACHE`,
/// `vyrn build`, and `vyrn emit-lowered`, a host that builds every body: each
/// as its exit code and standard error. The warm check gives what the cold one
/// wrote a closed entry for.
fn verdicts(t: &Tree) -> [(Option<i32>, String); 5] {
    let _ = std::fs::remove_dir_all(&t.cache);
    let cold = t.check(false);
    [cold, t.check(false), t.check(true), t.build(), t.report()]
}

/// The functions of `std/sgstate` its closed entry gives ([`loader::read_closed`]).
fn closed(t: &Tree) -> Vec<String> {
    let entry = (t.entries("closed-").into_iter()).find(|(_, text)| text.contains("sgstate.vyrn "));
    let (_, text) = entry.expect("a closed entry for std/sgstate");
    (text.lines())
        .filter_map(|l| l.rsplit_once(' '))
        .filter(|(m, _)| m.ends_with("sgstate.vyrn"))
        .map(|(_, n)| n.to_string())
        .collect()
}

/// Asserts that every host prints one verdict for `t`'s root, `code`.
fn agree(t: &Tree, entry: &str, code: i32) -> String {
    let [first, rest @ ..] = verdicts(t);
    assert_eq!(first.0, Some(code), "{entry}: {}", first.1);
    for v in rest {
        assert_eq!(v, first, "{entry}: a host printed another verdict");
    }
    first.1
}

/// A body that borrows its module's state across a call that may run a body
/// the program supplies is built in each program, so the program decides its
/// verdict under every host. A given body would keep its own load's verdict,
/// where no callback writes the state.
#[test]
fn a_std_body_whose_calls_open_is_judged_with_the_programs_callbacks() {
    for entry in [
        "walk",
        "viaOwn",
        "viaHelper",
        "viaLocal",
        "viaHooks",
        "viaGenericFn",
    ] {
        let quiet = state_tree("stdrows-open-quiet", &state_root(entry, "print(\"q\")"));
        agree(&quiet, entry, 0);
        let bumps = state_tree("stdrows-open-bumps", &state_root(entry, "bump()"));
        let err = agree(&bumps, entry, 1);
        assert!(
            err.contains("`names` is written here while"),
            "{entry}: {err}"
        );
        assert!(
            !closed(&bumps).contains(&entry.to_string()),
            "{entry} is given"
        );
    }
}

/// A member of an `any P` runs the program's impls, so a std body that calls one
/// is judged with them: `fire` writes the state the body reads across the call,
/// or waits where the body has no `await`.
#[test]
fn a_std_body_that_takes_an_any_protocol_is_judged_with_the_programs_impls() {
    let module = "\
export protocol Hook {
    fn fire(self) -> Int64
}

let mut names: Array<String> = [\"a\", \"b\"]

export fn bump() {
    names.push(\"c\")
}

export fn viaAny(hook: any Hook) -> Int64 {
    let s = names[0]
    let n = hook.fire()
    return s.byteLength + n
}
";
    let tree = |fire: &str| {
        let root = format!(
            "import {{ bump, viaAny, Hook }} from \"std/sgstate\"\n\
             import {{ sleep }} from \"std/task\"\n\n\
             type Mine = {{ n: Int64 }}\n\n\
             impl Hook for Mine {{\n    fn fire(self) -> Int64 {{\n        {fire}\n        \
             return self.n\n    }}\n}}\n\n\
             fn main() -> Int64 {{\n    return viaAny(Mine {{ n: 1 }})\n}}\n"
        );
        let t = tree_of("stdrows-any", &root);
        std::fs::write(t.std.join("sgstate.vyrn"), module).expect("write sgstate");
        t
    };
    agree(&tree("print(\"q\")"), "viaAny", 0);
    let bumps = tree("bump()");
    let err = agree(&bumps, "viaAny", 1);
    assert!(err.contains("`names` is written here while"), "{err}");
    let closed = bumps.entries("closed-");
    assert!(closed.iter().all(|(_, text)| !text.contains("viaAny")));
    let err = agree(&tree("await sleep(Duration.millis(1))"), "viaAny", 1);
    assert!(err.contains("`any Hook.fire` waits"), "{err}");
}

/// A body whose calls all have one answer in every program keeps its verdict
/// in every program, so a warm check gives it.
#[test]
fn a_std_body_whose_calls_close_is_given() {
    for entry in ["viaProto", "viaGeneric"] {
        let t = state_tree("stdrows-closed", &state_root(entry, "bump()"));
        agree(&t, entry, 0);
        assert!(
            closed(&t).contains(&entry.to_string()),
            "{entry} is not given"
        );
    }
}

/// `listDir` sorts with `sortBy`, whose row it brings: a program that calls only
/// `listDir` gives both, and one that sorts by itself reads `sortBy`'s body, for
/// `listDir`'s instance and its own.
#[test]
fn a_generic_only_std_bodies_call_is_given_and_one_the_program_calls_is_built() {
    let program = |own: &str| {
        format!(
            "import {{ listDir }} from \"std/files\"\n\n\
             fn main() -> Int64 {{\n    let n = match listDir(\".\") {{\n        \
             Ok(es) => es.length,\n        Err(e) => 0,\n    }}\n    return {own}\n}}\n"
        )
    };
    for (name, own) in [
        ("stdrows-generic", "n - n"),
        (
            "stdrows-generic-own",
            "[n, 0].sortBy(x -> 0 - x).length - 2",
        ),
    ] {
        agree(&tree_of(name, &program(own)), "listDir", 0);
    }
}

/// A program that imports a std module reads its rows, whatever they hold: one
/// program per module, checked as its entry is written, as it is read, and with
/// no cache.
#[test]
fn every_std_module_checks_alike_as_its_rows_are_written_and_read() {
    let t = tree("stdrows-every");
    let modules = vyrn_frontend::laws::std_modules(&t.std).expect("read std");
    let modules: Vec<String> = (modules.into_iter())
        .map(|(m, _)| m)
        .filter(|m| !m.contains('.'))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::Mutex::new(Vec::new());
    let accepted = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            s.spawn(|| loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(m) = modules.get(at) else {
                    return;
                };
                let root = t
                    .root
                    .with_file_name(format!("imports_{}.vyrn", m.replace('/', "_")));
                let text = format!(
                    "import * as m from \"std/{m}\"\n\nfn main() -> Int64 {{\n    return 0\n}}\n"
                );
                std::fs::write(&root, text).expect("write the program");
                let [written, read, none] = [false, false, true].map(|c| t.check_of(&root, c));
                let (code, err) = &written;
                if *code == Some(0) {
                    accepted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                let broken = !matches!(code, Some(0 | 1)) || err.contains("internal error");
                if broken || written != read || written != none {
                    let all = format!("std/{m}: {written:?}\n  read {read:?}\n  none {none:?}");
                    failed.lock().expect("no panic").push(all);
                }
            });
        }
    });
    let failed = failed.into_inner().expect("no panic");
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let accepted = accepted.into_inner();
    assert!(accepted >= 100, "{accepted} of {} accepted", modules.len());
}

/// The test reads calls, not borrows: a body with an open call is built in
/// each program even where no borrow is live across the call.
#[test]
fn a_std_body_with_an_open_call_is_built_though_no_borrow_spans_it() {
    for entry in ["walkEnded", "scalarAcross"] {
        let t = state_tree("stdrows-ended", &state_root(entry, "bump()"));
        agree(&t, entry, 0);
        assert!(!closed(&t).contains(&entry.to_string()), "{entry} is given");
    }
}

/// Immutable module state cannot be written, so no answer ends a borrow of
/// it: the body is given whatever it calls.
#[test]
fn a_std_body_reading_immutable_state_stays_given() {
    let t = state_tree("stdrows-state-fixed", &state_root("viaFixed", "bump()"));
    agree(&t, "viaFixed", 0);
    let spells: Vec<String> = (t.entries("interface-").into_iter())
        .filter(|(_, text)| text.contains("viaFixed"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(spells.len(), 1, "one interface entry names viaFixed");
    assert!(spells[0].contains("\nviaFixed "), "viaFixed is not given");
}

/// A protocol method named like a function a std body calls leaves that call
/// alone: std reaches no user protocol, so every host, cold, warm, without the
/// cache and under build, accepts the program as the std body's own load did.
#[test]
fn a_method_named_like_a_function_a_std_body_calls_leaves_the_call_alone() {
    let root = "import { cursorGet, Cursor } from \"std/stream\"\n\n\
                protocol Hd {\n    fn handleOf(read self) -> Int64\n}\n\n\
                impl Hd for Cursor {\n    fn handleOf(read self) -> Int64 {\n        return 0\n    }\n}\n\n\
                fn main() -> Int64 {\n    let c = Cursor { slot: 0, gen: 0 }\n    return cursorGet(c)\n}\n";
    let t = tree_of("stdrows-collision", root);
    agree(&t, "cursorGet", 0);
}

/// `std/sgstate`'s closed entry: its name and text.
fn closed_entry(t: &Tree) -> (String, String) {
    let entry = (t.entries("closed-").into_iter()).find(|(_, text)| text.contains("sgstate.vyrn "));
    entry.expect("a closed entry for std/sgstate")
}

/// `text`, a closed entry's, with `walk` added to the functions it gives, and
/// its tag line made under `key`; `None` keeps the entry's own tag.
fn forged(text: &str, key: Option<&str>) -> String {
    let (head, body) = text.split_once('\n').expect("a tag line");
    let module = (body.lines())
        .filter_map(|l| l.rsplit_once(' '))
        .find(|(m, _)| m.ends_with("sgstate.vyrn"))
        .map(|(m, _)| m)
        .expect("a function of std/sgstate");
    let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
    let count = (lines.iter().rposition(|l| l.parse::<usize>().is_ok())).expect("a count");
    let n: usize = lines[count].parse().expect("a count");
    lines[count] = (n + 1).to_string();
    lines.push(format!("{module} walk"));
    let body = lines.join("\n") + "\n";
    let head = match key {
        Some(k) => format!(
            "closed1 {}",
            vyrn_frontend::loader::gen_cache_tag(k, body.as_bytes())
        ),
        None => head.to_string(),
    };
    format!("{head}\n{body}")
}

/// A closed entry that does not read whole, under its own key, as the
/// module's own load wrote it, gives nothing: the program's callback still
/// decides `walk`'s verdict.
#[test]
fn a_damaged_closed_entry_gives_nothing() {
    let t = state_tree("stdrows-closed-damaged", &state_root("walk", "bump()"));
    let refused = agree(&t, "walk", 1);
    let (name, text) = closed_entry(&t);
    let path = t.entry(&name);
    let damages = [
        ("truncated", text[..text.len() / 2].to_string()),
        ("a wrong tag", forged(&text, None)),
        (
            "another key's tag",
            forged(&text, Some("closed-of-another-compiler")),
        ),
    ];
    for (why, damaged) in damages {
        std::fs::write(&path, damaged).expect("damage");
        assert_eq!(t.check(false), (Some(1), refused.clone()), "{why}");
        let again = std::fs::read_to_string(&path).expect("read");
        assert_eq!(
            unstamped(&again),
            unstamped(&text),
            "{why}: the entry was not written again"
        );
    }
}

/// An entry written for an older text of the module, or of a file its own
/// load read, gives nothing: the text hash keys it and its inputs stamp it.
#[test]
fn a_closed_entry_for_older_std_text_gives_nothing() {
    let t = state_tree("stdrows-closed-stale", &state_root("walk", "bump()"));
    let refused = agree(&t, "walk", 1);
    let (name, text) = closed_entry(&t);
    let module = t.std.join("sgstate.vyrn");
    std::fs::write(&module, format!("{STATE_MODULE}\n// an edit\n")).expect("edit");
    // The edited text has another key; the old entry, made to give `walk`
    // under its own key, records the old text.
    std::fs::write(t.entry(&name), forged(&text, Some(&name))).expect("forge");
    assert_eq!(t.check(false), (Some(1), refused.clone()), "older own text");
    std::fs::write(&module, STATE_MODULE).expect("restore");
    // The entry records each file the own load read; one other than the
    // module, edited, makes the entry stale.
    let input = (text.lines().skip(2))
        .filter_map(|l| l.split('\t').next())
        .find(|p| p.ends_with(".vyrn") && !p.ends_with("sgstate.vyrn"))
        .expect("an input besides std/sgstate");
    let s = std::fs::read_to_string(input).expect("read input");
    std::fs::write(input, format!("{s}\n// an edit\n")).expect("edit input");
    std::fs::write(t.entry(&name), forged(&text, Some(&name))).expect("forge");
    assert_eq!(t.check(false), (Some(1), refused), "older input text");
}
