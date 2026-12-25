//! Every root that declares a theorem, written in Lean's export format by
//! `vyrn emit-lean`, with what it wrote held to `tests/pins/lean-export.tsv`.
//! CI's `lean` job re-checks each export the pin lists with Lean's own
//! `nanoda_bin` and holds its count of checked constants to the pin's.

use std::path::{Path, PathBuf};

use crate::common;
use common::{norm, pin, roots_in, vyrn};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root")
}

/// Whether a line of `src` opens a theorem.
fn declares_theorem(src: &str) -> bool {
    let theorem =
        |l: &str| l.starts_with("theorem ") || l.starts_with("export ") && l.contains(" theorem ");
    src.lines().any(|l| theorem(l.trim_start()))
}

/// The folders of programs that a test or a page shows being refused.
const REFUSED: [&str; 2] = ["compiler/vyrn-cli/tests/", "site/refused/"];

#[test]
#[ignore = "exports every theorem-bearing root; run explicitly: cargo test -p vyrn-cli --test leanexport -- --ignored"]
fn every_theorem_bearing_root_exports() {
    let repo = repo_root();
    let mut roots = Vec::new();
    for dir in ["examples", "std", "site", "compiler/vyrn-cli/tests"] {
        roots_in(&repo.join(dir), &mut roots);
    }
    roots.retain(|r| std::fs::read_to_string(r).is_ok_and(|s| declares_theorem(&s)));
    roots.sort();
    assert!(!roots.is_empty(), "some root declares a theorem");
    let mut rows = Vec::new();
    for root in &roots {
        let rel = root
            .strip_prefix(&repo)
            .expect("a root under the repository");
        let rel = rel.to_string_lossy().replace('\\', "/");
        let out = vyrn()
            .arg("emit-lean")
            .arg(root)
            .output()
            .expect("vyrn runs");
        let said = norm(&out.stderr);
        if !out.status.success() {
            // Only the refusal corpus and the site's refused programs hold a
            // theorem its tactics do not prove.
            assert!(
                (REFUSED.iter()).any(|dir| rel.starts_with(dir)),
                "{rel} is refused: {said}"
            );
            rows.push(format!("{rel}\trefused\t-\t-\t-"));
            continue;
        }
        // "N theorems of the root module; D declarations, C constants"
        let counts: Vec<&str> = said
            .split(|c: char| !c.is_ascii_digit())
            .filter(|w| !w.is_empty())
            .collect();
        assert_eq!(counts.len(), 3, "{rel}: {said}");
        let text = String::from_utf8(out.stdout).expect("UTF-8 export");
        let terms = ["{\"meta\":", "{\"in\":", "{\"il\":", "{\"ie\":"];
        let decls = (text.lines()).filter(|l| !terms.iter().any(|t| l.starts_with(t)));
        assert_eq!(
            decls.count().to_string(),
            counts[1],
            "{rel}: one line per declaration"
        );
        rows.push(format!(
            "{rel}\texported\t{}\t{}\t{}",
            counts[0], counts[1], counts[2]
        ));
    }
    pin(
        "lean-export",
        "root\tverdict\ttheorems\tdeclarations\tconstants",
        rows,
    );
}
