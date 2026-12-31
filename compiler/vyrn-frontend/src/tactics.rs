//! What each tactic does, one row a word: the editor's hover and
//! `docs/tactics.md` read it.

use crate::ast::Tactic;

pub struct Row {
    pub word: &'static str,
    /// How the tactic is written.
    pub form: &'static str,
    /// What it does, in Markdown.
    pub says: &'static str,
}

/// Every tactic, in the order a reader meets them.
pub const ROWS: &[Row] = &[
    Row {
        word: "intro",
        form: "intro(a, b)",
        says: "Takes the goal's premises and `forall` variables, in order, and names each. \
               `p ==> q` becomes the goal `q` with `p` as a hypothesis.",
    },
    Row {
        word: "exact",
        form: "exact e",
        says:
            "Closes the goal with `e`, a hypothesis or a theorem that states it, or one applied to \
               its arguments: `exact comm(a, n + 1)`.",
    },
    Row {
        word: "apply",
        form: "apply e",
        says: "Uses a hypothesis or a theorem whose conclusion matches the goal. Each premise \
               the match does not settle becomes a goal.",
    },
    Row {
        word: "rw",
        form: "rw(p, q)",
        says: "Rewrites the goal with each equation once, left to right.",
    },
    Row {
        word: "simp",
        form: "simp(f, p)",
        says: "Unfolds each function and rewrites with each equation it names until none \
               applies, then closes the goal if its two sides are equal by definition. `simp` \
               alone names none.",
    },
    Row {
        word: "ring",
        form: "ring",
        says: "Closes an equation of sums and products, where both sides expand to the same \
               polynomial. In a theorem it reads no \
               hypothesis; in a `proof` block it reads the premises.",
    },
    Row {
        word: "rfl",
        form: "rfl",
        says: "Closes an equation whose two sides are equal by definition.",
    },
    Row {
        word: "omega",
        form: "omega",
        says: "Closes an equation or an order of linear arithmetic that follows from the \
               equations and orders among the hypotheses.",
    },
    Row {
        word: "bounds",
        form: "bounds",
        says: "Closes a goal of a function's `proof` block from its premises and their \
               products. A theorem cannot use it.",
    },
    Row {
        word: "decide",
        form: "decide",
        says: "Closes a claim with no variable in it, by computing whether it holds.",
    },
    Row {
        word: "turns",
        form: "turns",
        says: "Proves a claim about a function's `for` loop. Opens the claim as it stands \
               before the first element, then that a turn of the loop keeps it.",
    },
    Row {
        word: "induction",
        form: "induction n { Zero => .., Succ(k), ih => .. }",
        says: "Proves the goal for each constructor of `n`. An arm names the constructor's \
               fields, then the hypothesis that the goal holds for each field of `n`'s own type.",
    },
    Row {
        word: "cases",
        form: "cases p { true, h => .., false, h => .. }",
        says: "Splits the proof by the constructors of a hypothesis or a parameter, or by \
               whether a proposition holds. The arm `true` has the proposition as `h`, and \
               `false` its negation.",
    },
];

impl Tactic {
    /// The word that opens the tactic.
    pub fn word(&self) -> &'static str {
        match self {
            Tactic::Intro(_) => "intro",
            Tactic::Exact(_) => "exact",
            Tactic::Apply(_) => "apply",
            Tactic::Rw(_) => "rw",
            Tactic::Simp(_) => "simp",
            Tactic::Ring => "ring",
            Tactic::Rfl => "rfl",
            Tactic::Omega => "omega",
            Tactic::Bounds => "bounds",
            Tactic::Decide => "decide",
            Tactic::Turns => "turns",
            Tactic::Induction(..) => "induction",
            Tactic::Cases(..) => "cases",
        }
    }
}

/// The row of the tactic `word` opens.
pub fn row(word: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.word == word)
}
