//! std's record of its proved impls, `std/proved.lock`, is what checking
//! each std module gives ([`vyrn_frontend::proved::rows`]). A program reads the
//! record to meet a clause's bound on a built-in type without loading the
//! module that proves it. `VYRN_PIN=write` writes it.

use std::path::{Path, PathBuf};

use crate::common;

fn std_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../std")
        .canonicalize()
        .expect("the std tree")
}

fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[test]
fn std_proved_record_is_what_checking_std_gives() {
    let std = std_dir();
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
    let mut text = String::new();
    for path in files {
        let src = std::fs::read_to_string(&path).expect("read a std module");
        // Only a module that implements a protocol and states a theorem can
        // prove an impl.
        if !src.contains("theorem") || !src.contains("\nimpl") {
            continue;
        }
        let loaded = vyrn_lower::load_warned(
            &src,
            &slash(&path),
            &opts,
            &vyrn_frontend::loader::DiskResolver,
            Some(&*engine),
        );
        let Ok((program, _)) = loaded.0 else {
            panic!("{} checks", path.display());
        };
        let stem = path.file_stem().and_then(|s| s.to_str()).expect("a stem");
        // Every theorem the module states, its impls' included, is proved.
        if let Err(why) = vyrn_lower::theorem::library(&program, &format!("std.{stem}")) {
            panic!("{}: {why}", path.display());
        }
        for (p, k, ts) in vyrn_frontend::proved::rows(&program) {
            text.push_str(&format!("{stem}\t{p}\t{k}\t{ts}\n"));
        }
    }
    let file = std.join("proved.lock");
    if common::pin_write() {
        std::fs::write(&file, &text).expect("write std/proved.lock");
        return;
    }
    let have = std::fs::read_to_string(&file).unwrap_or_default();
    assert_eq!(
        have, text,
        "std/proved.lock is not what checking std gives; rewrite it with VYRN_PIN=write"
    );
}
