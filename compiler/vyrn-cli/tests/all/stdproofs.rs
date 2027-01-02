//! std's record of what the logic kernel answers, `std/proofs.lock`, is what
//! proving each std module as a root gives (`vyrn_lower::answers`). A build
//! reads the record, so it proves none of std again. `VYRN_PIN=write` writes
//! it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use vyrn_frontend::ast::FnId;
use vyrn_frontend::loader::Runs;

use crate::common;

/// For each generic function a module of `files` exports, the first program of
/// `examples` that imports it and that `load` loads: a generic body is one only where a program
/// calls it, and its claims name nothing of the type argument, so one program
/// answers for every other.
fn generic_uses<W>(
    files: &[PathBuf],
    examples: &Path,
    load: impl Fn(&PathBuf) -> Option<W>,
) -> Vec<W> {
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    let mut programs: Vec<PathBuf> = std::fs::read_dir(examples)
        .expect("read examples")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    programs.sort();
    let imports: Vec<(&PathBuf, String)> = programs.iter().map(|p| (p, read(p))).collect();
    let mut uses = std::collections::BTreeMap::new();
    for file in files {
        let module = file.file_stem().expect("a module").to_string_lossy();
        let from = format!("}} from \"std/{module}\"");
        let src = read(file);
        let generic = src.lines().filter_map(|l| {
            let name = l.strip_prefix("export fn ")?.split('(').next()?;
            Some(name.split_once('<')?.0)
        });
        for name in generic {
            let takes = |src: &str| {
                let line = src.lines().find(|l| l.ends_with(&from));
                line.and_then(|l| l.strip_prefix("import {")?.strip_suffix(&from))
                    .is_some_and(|l| l.split(',').any(|n| n.trim() == name))
            };
            for (p, _) in imports.iter().filter(|(_, src)| takes(src)) {
                if uses.entry(*p).or_insert_with(|| load(p)).is_some() {
                    break;
                }
            }
        }
    }
    uses.into_values().flatten().collect()
}

#[test]
#[ignore = "proves every std module, minutes on four cores"]
fn std_s_proofs_are_what_the_record_holds() {
    let std = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../std")
        .canonicalize()
        .expect("the std tree");
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let files = common::std_files(&std);
    let opts = |runs| vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&std)),
        expansions: vyrn_frontend::project::Expansions::shared(),
        runs,
        ..Default::default()
    };
    // A module that names an address claims something else of it in a native program, where
    // it has 64 bits.
    let native: Vec<PathBuf> = (files.iter())
        .filter(|p| {
            let src = std::fs::read_to_string(p).expect("read a module");
            src.contains("from \"std/runtime/address\"")
        })
        .cloned()
        .collect();
    assert!(!native.is_empty(), "no module names an address");
    let (engine_opts, native_opts) = (opts(Runs::Engine), opts(Runs::Native));
    let engine = vyrn_genwasm::engine();
    // A load runs generators, whose own proofs depend on what the generator
    // cache holds, so every module loads before the record starts.
    let load = |path: &PathBuf, opts| {
        let src = std::fs::read_to_string(path).expect("read a module");
        let at = slash(path);
        let disk = &vyrn_frontend::loader::DiskResolver;
        let loaded = vyrn_lower::load_warned(&src, &at, opts, disk, Some(&*engine));
        loaded.0.ok().map(|(_, world)| world)
    };
    let mut worlds = Vec::new();
    let all = files.iter().map(|p| (p, &engine_opts));
    for (path, opts) in all.chain(native.iter().map(|p| (p, &native_opts))) {
        match load(path, opts) {
            Some(world) => worlds.push(world),
            // `std/logic` is the kernel's own and loads as no root.
            None => assert!(path.ends_with("logic.vyrn"), "{} loads", path.display()),
        }
    }
    let examples = std.join("../examples");
    let mut programs = generic_uses(&files, &examples, |p| load(p, &engine_opts));
    programs.extend(generic_uses(&native, &examples, |p| load(p, &native_opts)));
    let sets = [worlds, programs];
    let prove = |set: usize| {
        let worlds = &sets[set];
        let next = AtomicUsize::new(0);
        let work = || {
            while let Some(world) = worlds.get(next.fetch_add(1, Ordering::Relaxed)) {
                for i in 0..world.fn_rows().len() {
                    world.body_at(FnId::nth(i));
                }
            }
        };
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
                let deep = std::thread::Builder::new().stack_size(1 << 30);
                deep.spawn_scoped(s, work).expect("a thread");
            }
        });
    };
    let text = vyrn_lower::answers::record(|| prove(0), &slash(&std), || prove(1));
    let file = std.join("proofs.lock");
    if common::pin_write() {
        std::fs::write(&file, &text).expect("write std/proofs.lock");
        return;
    }
    let have = std::fs::read_to_string(&file).unwrap_or_default();
    let row = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
    let (have, text) = (row(&have), row(&text));
    let only = |a: &[String], b: &[String]| {
        let b: std::collections::HashSet<&String> = b.iter().collect();
        a.iter().filter(|l| !b.contains(l)).count()
    };
    assert!(
        have == text,
        "std/proofs.lock is not what proving std gives: {} rows of it and {} of the proofs' are \
         the other's too; rewrite it with VYRN_PIN=write",
        have.len() - only(&have, &text),
        text.len() - only(&text, &have),
    );
}
