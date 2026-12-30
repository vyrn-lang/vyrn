//! Holds `docs/tactics.md` equal to the rows of `tactics.rs`, each with the
//! examples whose proofs use the tactic. `VYRN_PIN=write` writes the page.

use crate::common;
use common::*;
use std::collections::BTreeMap;
use vyrn_frontend::ast::{Tactic, TacticAt};
use vyrn_frontend::tactics::ROWS;
use vyrn_frontend::{lexer, parser};

const HEAD: &str = "# Tactics

A theorem's `{ .. }` and the cases of a function's `proof` block are lists of
tactics. Each one acts on the current goal: it closes the goal or leaves the
goals still to prove. The editor's hover on a tactic shows the same text and the
goal. [language.md](language.md) states the rules of a theorem.

`VYRN_PIN=write` writes this page from `compiler/vyrn-frontend/src/tactics.rs`
(the `tacticdoc` test), so change the table, not the page.
";

/// Where an example opens in the playground, whose proof tab shows its goals.
const OPEN: &str = "https://vyrn-lang.github.io/play.html\
                    #open=github.com/vyrn-lang/vyrn/blob/main/examples/";

/// The word of each tactic in `script`, an arm's own among them.
fn words(script: &[TacticAt], out: &mut Vec<&'static str>) {
    for t in script {
        out.push(t.tactic.word());
        if let Tactic::Induction(_, arms) | Tactic::Cases(_, arms) = &t.tactic {
            arms.iter().for_each(|a| words(&a.tactics, out));
        }
    }
}

#[test]
fn the_tactic_page_holds_every_tactic_and_its_examples() {
    let mut roots = Vec::new();
    roots_in(&examples_dir(), &mut roots);
    roots.sort();
    let mut uses = BTreeMap::<&str, Vec<String>>::new();
    for root in &roots {
        let src = std::fs::read_to_string(root).expect("the example reads");
        let Ok(program) = lexer::lex(&src).and_then(parser::parse) else {
            continue;
        };
        let mut used = Vec::new();
        for t in &program.theorems {
            words(&t.tactics, &mut used);
        }
        for case in program.functions.iter().flat_map(|f| &f.proof) {
            used.extend(case.tactics.iter().map(Tactic::word));
        }
        used.sort_unstable();
        used.dedup();
        let name = root.strip_prefix(examples_dir()).expect("under examples/");
        for word in used {
            let name = name.to_string_lossy().replace('\\', "/");
            uses.entry(word).or_default().push(name);
        }
    }
    let mut page = HEAD.to_string();
    for row in ROWS {
        let used = uses.remove(row.word);
        let used = used.unwrap_or_else(|| panic!("no example uses `{}`", row.word));
        let links: Vec<String> = (used.iter().take(3))
            .map(|n| format!("[{n}]({OPEN}{n})"))
            .collect();
        page.push_str(&format!(
            "\n## {}\n\n```\n{}\n```\n\n{}\n\nUsed in {}.\n",
            row.word,
            row.form,
            row.says,
            links.join(", ")
        ));
    }
    assert!(uses.is_empty(), "tactics with no row: {:?}", uses.keys());
    let file = examples_dir().join("../docs/tactics.md");
    if pin_write() {
        std::fs::write(&file, &page).expect("write the page");
        return;
    }
    let want = std::fs::read_to_string(&file).unwrap_or_default();
    if let Some(diff) = first_diff("docs/tactics.md", "written", &want, "built", &page) {
        panic!("docs/tactics.md has moved; rewrite it with VYRN_PIN=write\n{diff}");
    }
}
