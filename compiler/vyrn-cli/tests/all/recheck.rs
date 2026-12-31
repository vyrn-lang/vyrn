//! The editor's per-body recheck (`vyrn_frontend::checker::recheck`): after
//! every edit of a sequence, the analysis of a session that has analysed every
//! earlier text gives what a fresh session's analysis gives, byte for byte.
//!
//! Both sessions run the editor's pipeline (`analyze_judged` with
//! `vyrn_lower::JUDGE` and the generation engine) with the judgment memo. Each
//! fresh analysis has a session of its own, so it checks every body and walks
//! every body the lowering reaches. It also witnesses that a replayed body
//! writes what a checked one writes, and that a reused walk adds to the
//! worklist what a walk adds.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc};

use vyrn_frontend::loader::{DiskResolver, LoadOptions, ModuleResolver};
use vyrn_frontend::origin::OriginMaps;
use vyrn_frontend::session::Session;
use vyrn_frontend::Analysis;

use crate::common;

/// The disk, with some files' text replaced, as the editor's open buffers
/// replace them, keyed by [`OriginMaps::norm_path_key`]; and a remote import
/// the project's lock pins, from the cache, as the editor reads it.
struct Overlaid {
    texts: HashMap<String, String>,
    /// The directory of the project's `vyrn.json`.
    project: Option<String>,
}

impl ModuleResolver for Overlaid {
    fn read(&self, resolved: &str) -> Result<String, String> {
        if vyrn_frontend::loader::is_remote(resolved) {
            let dir = self.project.as_deref().ok_or("no project")?;
            let lock = vyrn_frontend::manifest::Lock::in_project(dir)?;
            let (_, sha) = lock.entries.get(resolved).ok_or("not pinned")?;
            return vyrn_frontend::manifest::pinned_blob(Some(dir), sha)
                .unwrap_or(Err("not cached".to_string()));
        }
        match self.texts.get(&OriginMaps::norm_path_key(resolved)) {
            Some(text) => Ok(text.clone()),
            None => DiskResolver.read(resolved),
        }
    }
    fn list_kinds(&self, resolved: &str) -> Result<Vec<String>, String> {
        DiskResolver.list_kinds(resolved)
    }
    fn gen_cache_get(&self, key: &str) -> Option<String> {
        DiskResolver.gen_cache_get(key)
    }
    fn gen_cache_put(&self, key: &str, value: &str) {
        DiskResolver.gen_cache_put(key, value)
    }
}

/// One edit: the root's text, the other files it replaces, and whether a
/// check of it refuses something.
struct Edit {
    what: &'static str,
    root: String,
    overlays: HashMap<String, String>,
    refused: bool,
}

/// What the editor shows of an analysis: diagnostics, relocated diagnostics,
/// typed bindings and memory notes; and the lowering's generic `instances`.
fn shown(a: &Analysis, instances: &[String]) -> String {
    format!(
        "{:#?}\n{:#?}\n{:#?}\n{:#?}\n{instances:#?}",
        a.diagnostics, a.remapped, a.locals, a.memory
    )
}

/// The analysis of `e` in the project `path` lies in, loaded as the editor
/// loads it under `session`.
fn analyze(path: &str, e: &Edit, session: &Arc<Session>) -> Analysis {
    let (opts, resolver) = linker(path, e, session);
    let engine = vyrn_genwasm::engine();
    vyrn_frontend::analyze_judged(
        &e.root,
        Some((path, &opts, &resolver)),
        Some(&*engine),
        &vyrn_lower::JUDGE,
    )
}

/// The generic instances the editor's lowering of `e` makes, in the World's
/// order; none for a program that does not load.
fn instances(path: &str, e: &Edit, session: &Arc<Session>) -> Vec<String> {
    let (opts, resolver) = linker(path, e, session);
    let engine = vyrn_genwasm::engine();
    let Ok(p) = vyrn_lower::load(&e.root, path, &opts, &resolver, Some(&*engine)) else {
        return Vec::new();
    };
    let record = std::sync::Arc::new(vyrn_frontend::checker::record(&p));
    let world = vyrn_lower::refusals(&p, record).1;
    (world.fn_rows().iter())
        .filter(|r| r.generic.is_some())
        .map(|r| r.name.to_string())
        .collect()
}

/// The load options and the resolver of `e` in the project `path` lies in,
/// as the editor loads it under `session`.
fn linker(path: &str, e: &Edit, session: &Arc<Session>) -> (LoadOptions, Overlaid) {
    let mut opts = LoadOptions {
        std_root: vyrn_frontend::manifest::std_root(),
        session: Some(session.clone()),
        ..Default::default()
    };
    let mut resolver = Overlaid {
        texts: e.overlays.clone(),
        project: None,
    };
    let dir = Path::new(path).parent().expect("a file has a directory");
    if let Some(m) = vyrn_frontend::manifest::find(dir).expect("the manifest parses") {
        opts.aliases = m.dependencies.into_iter().collect();
        opts.alias_base = Some(m.dir.clone());
        opts.audience = m.audience;
        opts.artifacts = m.artifacts;
        resolver.project = Some(m.dir);
    }
    (opts, resolver)
}

/// Runs `f` on a fresh thread with the editor's stack.
fn on_fresh_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(f)
        .expect("spawn an analysis thread")
        .join()
        .expect("the analysis thread panicked")
}

/// Replays `edits` over the program at `path` in one editing session, and
/// compares each analysis with a fresh session's. Returns how many bodies the
/// editing session checked and replayed for each edit.
fn replay(path: &Path, edits: Vec<Edit>) -> Vec<(u64, u64)> {
    let path = path.to_string_lossy().replace('\\', "/");
    let edits = std::sync::Arc::new(edits);
    let (ask, asked) = mpsc::channel::<usize>();
    let (tell, told) = mpsc::channel::<(String, (u64, u64))>();
    let (p, es) = (path.clone(), edits.clone());
    let editor = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let session = Session::new(true);
            for i in asked {
                let _ = session.recheck_tally();
                let a = analyze(&p, &es[i], &session);
                let tally = session.recheck_tally();
                let shown = shown(&a, &instances(&p, &es[i], &session));
                tell.send((shown, tally)).expect("the test listens");
            }
        })
        .expect("spawn the editing thread");
    let mut rechecked = Vec::new();
    for (i, e) in edits.iter().enumerate() {
        ask.send(i).expect("the editing thread listens");
        let (incremental, (checked, replayed)) = told.recv().expect("the editing thread answers");
        let (p, es) = (path.clone(), edits.clone());
        let fresh = on_fresh_thread(move || {
            let a = analyze(&p, &es[i], &Session::new(true));
            (
                shown(&a, &instances(&p, &es[i], &Session::new(true))),
                a.diagnostics,
            )
        });
        let parse = fresh.1.iter().find(|d| d.stage == "parse");
        assert!(parse.is_none(), "{path}, {}: {parse:?}", e.what);
        let errors = fresh
            .1
            .iter()
            .any(|d| d.severity == vyrn_frontend::diagnostics::Severity::Error);
        assert_eq!(errors, e.refused, "{path}, {}: {:#?}", e.what, fresh.1);
        if let Some(d) =
            common::first_diff("analysis", "fresh", &fresh.0, "incremental", &incremental)
        {
            panic!(
                "{path}, {}: {checked} checked, {replayed} replayed\n{d}",
                e.what
            );
        }
        eprintln!("{path}: {}: {checked} checked, {replayed} replayed", e.what);
        rechecked.push((checked, replayed));
    }
    drop(ask);
    editor.join().expect("the editing thread panicked");
    rechecked
}

const ADDED: &str = "\nfn recheckAdded(x: Int64) -> Int64 {\n    return x\n}\n";
const ADDED_STR: &str = "\nfn recheckAdded(x: String) -> Int64 {\n    return 1\n}\n";
const RENAMED: &str = "\nfn recheckRenamed(x: Int64) -> Int64 {\n    return x\n}\n";
const CALLER: &str = "\nfn recheckCaller() -> Int64 {\n    return recheckAdded(1)\n}\n";
const POINT_A: &str = "\ntype RecheckPoint = { a: Int64 }\n";
const POINT_B: &str = "\ntype RecheckPoint = { b: Int64 }\n";
const FIELD: &str = "\nfn recheckField(p: RecheckPoint) -> Int64 {\n    return p.a\n}\n";
const STATE: &str = "\nlet recheckState: Int64 = 1\n";
const STATE_STR: &str = "\nlet recheckState: String = \"a\"\n";
const READER: &str = "\nfn recheckRead() -> Int64 {\n    return recheckState + 1\n}\n";
const TEST_OK: &str = "\ntest \"recheck\" {\n    recheckEq(recheckAdded(1), 1)\n}\nimport { assertEq as recheckEq } from \"std/assert\"\n";
const TEST_BAD: &str = "\ntest \"recheck\" {\n    recheckEq(recheckAdded(1), \"a\")\n}\nimport { assertEq as recheckEq } from \"std/assert\"\n";
/// One generic body instantiated at two types, each calling another generic.
const GENERIC: &str = "\nfn recheckOne<T>(x: T) -> Int64 {\n    return 1\n}\n\nfn recheckPair<T>(x: T) -> Int64 {\n    return recheckOne(x)\n}\n\nfn recheckBoth() -> Int64 {\n    return recheckPair(1) + recheckPair(\"a\")\n}\n";
/// A private function of `std/strings`: a root declaration of the same name
/// renames both apart, which rewrites the module's bodies and keeps its text.
const COLLIDE: &str = "\nfn isAsciiSpace(b: Int64) -> String {\n    return \"\"\n}\n";
/// Root declarations the world fingerprint holds: a protocol, an impl of it and
/// a validated type.
const SIZED: &str = "\nprotocol RecheckSized {\n    fn recheckSize(self) -> Int64\n}\n\nimpl RecheckSized for RecheckPoint {\n    fn recheckSize(self) -> Int64 {\n        return self.a\n    }\n}\n\ntype RecheckPort = Int64 where value >= 1\n";
/// [`SIZED`] with a doc comment on the protocol and on its member.
const SIZED_DOC: &str = "\n/// Has a size.\nprotocol RecheckSized {\n    /// The size.\n    fn recheckSize(self) -> Int64\n}\n\nimpl RecheckSized for RecheckPoint {\n    fn recheckSize(self) -> Int64 {\n        return self.a\n    }\n}\n\ntype RecheckPort = Int64 where value >= 1\n";

/// The edits every program takes, from its text `base`: each kind of
/// dependency changes once and changes back.
fn edits(base: &str) -> Vec<Edit> {
    let at = base.rfind("\nfn ").expect("the root declares a function") + 1;
    let brace = at + base[at..].find("{\n").expect("the body opens on its line");
    let body = format!(
        "{} let recheckLocal = 1{}",
        &base[..=brace],
        &base[brace + 1..]
    );
    let all = |parts: &[&str]| format!("{base}{}", parts.concat());
    let typed = [ADDED, CALLER, POINT_A, FIELD, STATE, READER];
    let mut tested = typed.to_vec();
    tested.push(TEST_OK);
    let mut collided = tested.clone();
    collided.push(COLLIDE);
    let mut sized = collided.clone();
    sized.push(SIZED);
    let mut documented = collided.clone();
    documented.push(SIZED_DOC);
    let steps: Vec<(&'static str, String, bool)> = vec![
        ("no edit", base.to_string(), false),
        ("an edit inside the last function's body", body, false),
        ("add a function and a caller", all(&[ADDED, CALLER]), false),
        (
            "change the signature the caller reads",
            all(&[ADDED_STR, CALLER]),
            true,
        ),
        ("change it back", all(&[ADDED, CALLER]), false),
        ("remove the function the caller calls", all(&[CALLER]), true),
        ("declare it again", all(&[ADDED, CALLER]), false),
        ("rename it", all(&[RENAMED, CALLER]), true),
        ("rename it back", all(&[ADDED, CALLER]), false),
        (
            "add a type and a reader of its field",
            all(&[ADDED, CALLER, POINT_A, FIELD]),
            false,
        ),
        (
            "rename the field",
            all(&[ADDED, CALLER, POINT_B, FIELD]),
            true,
        ),
        ("add module state and its reader", all(&typed), false),
        (
            "change the state's type",
            all(&[ADDED, CALLER, POINT_A, FIELD, STATE_STR, READER]),
            true,
        ),
        ("add a test", all(&tested), false),
        (
            "edit the test",
            all(&[&typed[..], &[TEST_BAD]].concat()),
            true,
        ),
        (
            "collide with a private name of std/strings",
            all(&collided),
            false,
        ),
        (
            "add a protocol, an impl and a validated type",
            all(&sized),
            false,
        ),
        (
            "document the protocol and its member",
            all(&documented),
            false,
        ),
        ("move every line", format!("\n{}", all(&sized)), false),
        ("instantiate a generic at two types", all(&[GENERIC]), false),
        ("back to the start", base.to_string(), false),
    ];
    (steps.into_iter())
        .map(|(what, root, refused)| Edit {
            what,
            root,
            overlays: HashMap::new(),
            refused,
        })
        .collect()
}

fn program(rel: &str) -> (std::path::PathBuf, String) {
    let path = common::examples_dir()
        .join("..")
        .join(rel)
        .canonicalize()
        .unwrap();
    let path = std::path::PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"));
    let text = std::fs::read_to_string(&path).expect("read the program");
    (path, text)
}

#[test]
#[ignore = "walks corpus programs; in the gate list"]
fn corpus_edits_recheck_as_a_fresh_check() {
    for rel in [
        "site/export.vyrn",
        "examples/bin/server.vyrn",
        "examples/simdbench.vyrn",
    ] {
        let (path, text) = program(rel);
        let steps = edits(&text);
        let moved = (steps.iter().position(|e| e.what == "move every line"))
            .expect("the edits move every line");
        let rechecked = replay(&path, steps);
        // The second edit is inside one body, so most bodies are replayed.
        let (checked, replayed) = rechecked[1];
        assert!(
            replayed > checked,
            "{rel}, the body edit: {checked} checked, {replayed} replayed"
        );
        // A moved line moves no part of the world, so every body the root does
        // not hold is replayed: all but the root's, which the move rechecks.
        let all = checked + replayed;
        let (checked, replayed) = rechecked[moved];
        assert!(
            replayed >= all - checked,
            "{rel}, the moved line: {checked} checked, {replayed} replayed of {all}"
        );
    }
}

/// A line put above every body moves no body's text, so each is replayed
/// with its lines moved, except one whose check refused, because a sentence
/// may name a line. A body that inlines a projection, as `std/stream`'s read of
/// a slot does, is checked on every check: the unedited program counts those.
#[test]
#[ignore = "walks corpus programs; in the gate list"]
fn a_moved_body_is_replayed_on_its_new_lines() {
    let (path, text) = program("site/export.vyrn");
    let refused = format!("{text}{ADDED}{TEST_BAD}");
    let steps = [
        (text.clone(), false),
        (text.clone(), false),
        (format!("\n{text}"), false),
        (refused.clone(), true),
        (refused.clone(), true),
        (format!("\n\n{refused}"), true),
    ];
    let steps = steps.into_iter().map(|(root, refused)| Edit {
        what: "move every line",
        root,
        overlays: HashMap::new(),
        refused,
    });
    let rechecked = replay(&path, steps.collect());
    let (always, replayed) = rechecked[1];
    assert!(replayed > 100 * always, "unedited: {:?}", rechecked[1]);
    assert_eq!(
        rechecked[2].0, always,
        "the moved program: {:?}",
        rechecked[2]
    );
    // The move adds the refused body alone to what the same refusal checks. Each
    // analysis types it once, or twice in a program that holds an `any P` or asks
    // for implied impls.
    let refusal = rechecked[5].0 - rechecked[4].0;
    assert!(
        (1..=2).contains(&refusal),
        "the refusal and the moved refusal: {:?}",
        &rechecked[4..]
    );
}

/// A panic's site is no part of its body's text, so `std/regex`, which
/// panics in many bodies, is replayed whole after a moved line.
#[test]
#[ignore = "walks corpus programs; in the gate list"]
fn a_moved_panic_is_replayed() {
    let (path, text) = program("std/regex.vyrn");
    let steps = [text.clone(), format!("\n{text}")].map(|root| Edit {
        what: "move every line",
        root,
        overlays: HashMap::new(),
        refused: false,
    });
    let rechecked = replay(&path, steps.into());
    assert_eq!(rechecked[1].0, 0, "the moved module: {:?}", rechecked[1]);
}

/// A generator's input is an open buffer the root does not name. Its edit
/// changes what the generator writes, so the edit checks a body again.
#[test]
#[ignore = "walks corpus programs; in the gate list"]
fn a_generator_input_edit_rechecks_as_a_fresh_check() {
    let (path, text) = program("examples/gendemo.vyrn");
    let csv = path.with_file_name("data").join("palette.csv");
    let csv_text = std::fs::read_to_string(&csv).expect("read the generator's input");
    let csv = OriginMaps::norm_path_key(&csv.to_string_lossy());
    let mut steps = edits(&text);
    let at = steps.len();
    for (what, more) in [
        ("edit the generator's input", ",extra"),
        ("change the input back", ""),
    ] {
        steps.push(Edit {
            what,
            root: text.clone(),
            overlays: HashMap::from([(csv.clone(), format!("{csv_text}{more}"))]),
            refused: false,
        });
    }
    let rechecked = replay(&path, steps);
    assert!(
        rechecked[at].0 > 0,
        "the generator's input edit reached no body"
    );
}

/// A module the root imports, open in the editor beside it.
const KIT: &str = r#"
export type KitPoint = { export a: Int64, export b: Int64 }

export protocol KitSized {
    fn kitSize(self) -> Int64
}

impl KitSized for KitPoint {
    fn kitSize(self) -> Int64 {
        return self.a
    }
}

let kitSeed = 3

/// The sum of `p`.
export fn kitSum(p: KitPoint) -> Int64 {
    return kitInner(p.a) + p.b + kitSeed
}

fn kitInner(x: Int64) -> Int64 {
    return x * 2
}

export fn kitOther(x: Int64) -> Int64 {
    return x - 1
}
"#;

/// The edits of an imported module, each after the last: a body, a head its
/// readers read, a line above every body, a type and a protocol. An edit inside
/// one body checks that body and those checked on every check, and no other.
#[test]
fn an_edit_of_an_imported_module_rechecks_what_it_changed() {
    let path = common::examples_dir().join("fib.vyrn");
    let path = std::path::PathBuf::from(path.canonicalize().unwrap());
    let path = std::path::PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"));
    let kit = path.with_file_name("recheckKit.vyrn");
    let kit = OriginMaps::norm_path_key(&kit.to_string_lossy());
    let root = r#"import { print } from "std/io"
import { KitPoint, KitSized, kitSum, kitOther } from "./recheckKit"

fn both(p: KitPoint) -> Int64 {
    return kitSum(p) + p.kitSize()
}

fn main() -> Int64 {
    print("\{both(KitPoint { a: 1, b: 2 })} \{kitOther(4)}")
    return 0
}
"#;
    let step = |what, (from, to): (&str, &str), refused| {
        assert!(KIT.contains(from), "{what}");
        Edit {
            what,
            root: root.to_string(),
            overlays: HashMap::from([(kit.clone(), KIT.replacen(from, to, 1))]),
            refused,
        }
    };
    let rechecked = replay(
        &path,
        vec![
            step("the module", ("", ""), false),
            step("the module again", ("", ""), false),
            step("a body", ("x * 2", "x * 3"), false),
            step(
                "move every line",
                ("\nexport type", "\n\n\nexport type"),
                false,
            ),
            step("a doc", ("The sum", "The whole sum"), false),
            step(
                "a private head",
                ("kitInner(x: Int64)", "kitInner(x: Int32)"),
                true,
            ),
            step(
                "an exported head",
                ("kitOther(x: Int64)", "kitOther(x: String)"),
                true,
            ),
            step("a field", ("export b: Int64", "export b: String"), true),
            step("a state", ("kitSeed = 3", "kitSeed = \"3\""), true),
            step(
                "a member",
                ("kitSize(self) -> Int64\n}", "kitSize(self) -> Int32\n}"),
                true,
            ),
            step("the module back", ("", ""), false),
        ],
    );
    let (always, replayed) = rechecked[1];
    assert!(replayed > always, "unedited: {:?}", rechecked[1]);
    assert_eq!(rechecked[2].0, always + 1, "the body: {:?}", rechecked[2]);
    // The move also puts the edited body back, and a doc is no body's text.
    assert_eq!(rechecked[3].0, always + 1, "moved: {:?}", rechecked[3]);
    assert_eq!(rechecked[4].0, always, "a doc: {:?}", rechecked[4]);
}

/// Each part of a function's or a type's head is in the keys of the bodies that
/// read it, in an imported module and in the root: after an edit of one part the
/// replay answers as a fresh check does.
#[test]
fn an_edit_of_any_part_of_a_head_rechecks_what_reads_it() {
    const ROOT: &str = r#"import { print } from "std/io"
import { K, inc, big, twice, gen, st } from "./recheckKit"
fn f(n: Int64) -> Int64 effects trap { return inc(n) }
fn main() -> Int64 {
    print("\{f(1)} \{big(3)} \{twice(2)} \{gen(4)} \{st()} \{K { a: 1 } == K { a: 1 }}")
    return 0
}
"#;
    const KIT: &str = r#"import { max } from "std/math"
export type K = { export a: Int64 }
export fn inc(n: Int64) -> Int64 { return n + 1 }
export fn big(n: Int64 where value > 0) -> Int64 { return twice(n) }
export fn twice(n: Int64) -> Int64 where value == n + n { return n + n }
export fn gen<T: Eq>(x: T) -> Bool { return x == x }
let mut s = 1
export fn st() -> Int64 { s = s + 1 return s }
fn user() -> Int64 { return big(2) + max(1, 2) }
"#;
    // What each edit replaces in the module, and whether the check then refuses.
    let kit = [
        ("value == n + n", "value == zz", true),
        ("value == n + n", "n", true),
        ("value == n + n", "value == n", false),
        (" where value == n + n", "", false),
        (
            "inc(n: Int64) -> Int64",
            "inc(n: Int64) -> Int64 effects alloc",
            false,
        ),
        ("st() -> Int64", "st() -> Int64 effects alloc", true),
        ("value > 0", "value > 5", false),
        ("value > 0", "value > \"a\"", true),
        ("T: Eq", "T", true),
        ("T: Eq", "T: Ord", false),
        ("export fn inc", "fn inc", true),
        ("export fn inc", "export to \"./other\" fn inc", true),
        ("export a", "a", true),
        ("import { max } from \"std/math\"", "", true),
        ("let mut s", "let s", true),
        (
            "fn user",
            "fn f(n: Int64) -> Int64 { return n }\nfn user",
            false,
        ),
    ];
    let path = common::examples_dir()
        .join("fib.vyrn")
        .canonicalize()
        .unwrap();
    let kit_path = path.with_file_name("recheckKit.vyrn");
    let kit_path = OriginMaps::norm_path_key(&kit_path.to_string_lossy());
    let step = |what, root: &str, kit: String, refused| Edit {
        what,
        root: root.to_string(),
        overlays: HashMap::from([(kit_path.clone(), kit)]),
        refused,
    };
    let mut edits = vec![step("the start", ROOT, KIT.to_string(), false)];
    for (from, to, refused) in kit {
        assert!(KIT.contains(from), "{from}");
        edits.push(step(to, ROOT, KIT.replacen(from, to, 1), refused));
        edits.push(step("back", ROOT, KIT.to_string(), false));
    }
    let own = "fn twice(n: Int64) -> Int64 where value == n + n { return n + n }\n\
               fn main() -> Int64 { return twice(2) }\n";
    let bad = own.replace("value == n + n", "value == zz");
    edits.push(step("the root's own", own, KIT.to_string(), false));
    edits.push(step("its clause", &bad, KIT.to_string(), true));
    edits.push(step("back", own, KIT.to_string(), false));
    replay(&path, edits);
}
