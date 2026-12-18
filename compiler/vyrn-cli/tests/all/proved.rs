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

/// A project's proved module records the impls it proves in the project's
/// `vyrn.lock` when a check proves it. A program that does not load the
/// module meets a clause's bound by the record, and without the row it does
/// not, so the promise that needs the clause is refused, naming the impl.
#[test]
fn a_projects_proved_impls_meet_a_bound_without_loading_their_module() {
    let dir = common::scratch("proved-impls");
    let write = |rel: &str, text: &str| {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "vyrn.json",
        r#"{ "name": "keys", "main": "src/main.vyrn", "proved": ["src/keys/*.vyrn"] }"#,
    );
    write(
        "src/point.vyrn",
        "export type Point = { export x: Int64 }\nimpl Eq for Point {}\nimpl Hashable for Point {}\n",
    );
    write(
        "src/keys/lawful.vyrn",
        "import { Point } from \"../point\"\n\
         import { LawfulEq, LawfulHash } from \"std/lawful\"\n\n\
         impl LawfulEq for Point {}\n\
         impl LawfulHash for Point {}\n",
    );
    write(
        "src/main.vyrn",
        "import { Point } from \"./point\"\n\n\
         fn found(m: Map<Point, Int64>, k: Point where m.has(value)) -> Int64 {\n    \
             return m.length\n}\n\n\
         fn main() -> Int64 {\n    \
             let mut m: Map<Point, Int64> = [:]\n    \
             let p = Point { x: 1 }\n    \
             m[p.copy()] = 2\n    \
             return found(m, p) - 1\n}\n",
    );
    let check = |file: &str| {
        let out = common::vyrn()
            .current_dir(&dir)
            .env("VYRN_STD", std_dir())
            .args(["check", file])
            .output()
            .expect("run vyrn");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    let (ok, err) = check("src/main.vyrn");
    assert!(!ok && err.contains("no impl gives `Point` that"), "{err}");
    let (ok, err) = check("src/keys/lawful.vyrn");
    assert!(ok, "{err}");
    let lock = std::fs::read_to_string(dir.join("vyrn.lock")).expect("the lock");
    assert_eq!(
        lock,
        "proved:src/keys/lawful\tLawfulEq\tsrc/point:Point\treflexive sound\n\
         proved:src/keys/lawful\tLawfulHash\tsrc/point:Point\trespects\n"
    );
    let (ok, err) = check("src/main.vyrn");
    assert!(ok, "{err}");
    let kept: String = (lock.lines())
        .filter(|l| !l.contains("LawfulHash"))
        .flat_map(|l| [l, "\n"])
        .collect();
    std::fs::write(dir.join("vyrn.lock"), kept).unwrap();
    let (ok, err) = check("src/main.vyrn");
    assert!(
        !ok && err.contains("only where `Point: LawfulHash`, and no impl gives `Point` that"),
        "{err}"
    );
}
