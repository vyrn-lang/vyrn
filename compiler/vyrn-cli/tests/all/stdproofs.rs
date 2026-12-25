//! std's record of what the logic kernel answers, `std/proofs.lock`, is what
//! proving each std module as a root gives (`vyrn_lower::answers`). A build
//! reads the record, so it proves none of std again. `VYRN_PIN=write` writes
//! it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use vyrn_frontend::ast::FnId;

use crate::common;

#[test]
#[ignore = "proves every std module, minutes on four cores"]
fn std_s_proofs_are_what_the_record_holds() {
    let std = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../std")
        .canonicalize()
        .expect("the std tree");
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&std)
        .expect("read std")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    files.sort();
    let opts = vyrn_frontend::loader::LoadOptions {
        std_root: Some(slash(&std)),
        expansions: vyrn_frontend::project::Expansions::shared(),
        ..Default::default()
    };
    let engine = vyrn_genwasm::engine();
    // A load runs generators, whose own proofs depend on what the generator
    // cache holds, so every module loads before the record starts.
    let worlds: Vec<_> = (files.iter())
        .filter_map(|path| {
            let src = std::fs::read_to_string(path).expect("read a std module");
            let at = slash(path);
            let disk = &vyrn_frontend::loader::DiskResolver;
            let loaded = vyrn_lower::load_warned(&src, &at, &opts, disk, Some(&*engine));
            // `std/logic` is the kernel's own and loads as no root.
            loaded.0.ok().map(|(_, world)| world)
        })
        .collect();
    assert!(worlds.len() + 1 >= files.len(), "every std module loads");
    let text = vyrn_lower::answers::record(|| {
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
    });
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
