//! Holds `docs/refusals.md` equal to the rows of `rules.rs`, each with the
//! simplest program under `tests/` that the compiler refuses by it.
//! `VYRN_PIN=write` writes the page.

use crate::common;
use common::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use vyrn_frontend::rules::Rule;

const HEAD: &str = "# Refusals

Every rule the compiler refuses a program by, in the order of its table,
`compiler/vyrn-frontend/src/rules.rs`. A name in braces stands for a part of
your program. An example is the simplest program in the test suite whose
refusal states the rule. A row that only names a way out is a `fix:` line
under another rule. The editor shows a rule's name beside its message.

`VYRN_PIN=write` writes this page from the table (the `refusaldoc` test), so
change the table, not the page.
";

/// The rules `root` is refused by, each once, as the editor's analysis states
/// them.
fn refused_by(root: &Path) -> Vec<&'static str> {
    let src = std::fs::read_to_string(root).expect("the program reads");
    let root = root.to_string_lossy().replace('\\', "/");
    let opts = cli_load(&root);
    let a = vyrn_frontend::analyze_judged(
        &src,
        Some((&root, &opts, &vyrn_frontend::loader::DiskResolver)),
        Some(&*vyrn_genwasm::engine()),
        &vyrn_lower::JUDGE,
    );
    let mut rules: Vec<_> = (a.diagnostics.iter())
        .flat_map(|d| d.rule.iter().chain(&d.more).map(Rule::name))
        .collect();
    rules.sort_unstable();
    rules.dedup();
    rules
}

#[test]
#[ignore = "analyses every program under tests/; run explicitly: cargo test -p vyrn-cli --test all -- --ignored refusaldoc::"]
fn the_refusal_page_holds_every_rule_and_its_example() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .canonicalize()
        .expect("the tests directory exists");
    let mut roots = Vec::new();
    roots_in(&tests, &mut roots);
    // A program refused by fewer rules is the simpler example, then a shorter one.
    let best = Mutex::new(BTreeMap::<&str, (usize, u64, String)>::new());
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            std::thread::Builder::new()
                .stack_size(vyrn_frontend::trap::DEEP_STACK_BYTES)
                .spawn_scoped(s, || {
                    while let Some(root) = roots.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let rules = refused_by(root);
                        let size = std::fs::metadata(root).expect("the program exists").len();
                        let name = (root.strip_prefix(&tests).expect("a root is under tests/"))
                            .to_string_lossy()
                            .replace('\\', "/");
                        let mut best = best.lock().unwrap();
                        for rule in &rules {
                            let row = (rules.len(), size, name.clone());
                            let held = best.entry(*rule).or_insert_with(|| row.clone());
                            *held = row.min(held.clone());
                        }
                    }
                })
                .expect("the thread starts");
        }
    });
    let best = best.into_inner().unwrap();
    let mut page = HEAD.to_string();
    for row in Rule::ROWS {
        page.push_str(&format!("\n## {}\n\n{}\n", row.name, row.says));
        if !row.fixes.is_empty() {
            page.push('\n');
        }
        for fix in row.fixes {
            page.push_str(&format!("- Fix: {fix}\n"));
        }
        if let Some((_, _, at)) = best.get(row.name) {
            page.push_str(&format!("\n[Example](../compiler/vyrn-cli/tests/{at})\n"));
        }
    }
    println!(
        "rules: {}, with an example: {}",
        Rule::ROWS.len(),
        best.len()
    );
    let file = tests.join("../../../docs/refusals.md");
    if pin_write() {
        std::fs::write(&file, &page).expect("write the page");
        return;
    }
    let want = std::fs::read_to_string(&file).unwrap_or_default();
    if let Some(diff) = first_diff("docs/refusals.md", "written", &want, "built", &page) {
        panic!("docs/refusals.md has moved; rewrite it with VYRN_PIN=write\n{diff}");
    }
}
