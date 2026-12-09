//! The laws lock: the clauses std's exported functions state, recorded in
//! `std/laws.lock` beside the modules, so that a promise to a caller outside
//! the build only strengthens. A result clause may gain conjuncts and a
//! parameter clause may lose them; the load of a std root refuses the rest
//! ([`refused`]), and `vyrn laws accept` records them ([`record`]).
//!
//! One clause implies another where it holds each of the other's
//! conjuncts, spelled alike ([`crate::core::check::spelled`]). The test is
//! sound and incomplete: a clause rewritten into an equivalent one reads as
//! lost, and only `accept` records it.
//!
//! A row is one exported function: its module's file stem, its name, then a
//! column per conjunct, `param: conjunct` or `-> conjunct`, in source order.
//! A function with no clause keeps a row, so a first parameter clause reads
//! as a stronger requirement, not as a new function.

use crate::ast::{Expr, Program};
use crate::rules::{rule, Rule};

/// The lock's file name, in the directory of the modules it records.
pub const LOCK: &str = "laws.lock";

/// The prefix of a result conjunct's column.
const RESULT: &str = "-> ";

/// One exported function's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Law {
    pub module: String,
    pub name: String,
    /// `param: conjunct` per parameter conjunct, then `-> conjunct` per
    /// result conjunct.
    pub clauses: Vec<String>,
    /// The function's line; 0 for a row read from the lock.
    pub line: usize,
}

/// The rows of `program`'s exported and intrinsic functions, `module` being
/// its file stem.
pub fn stated(module: &str, program: &Program) -> Vec<Law> {
    // An `intrinsic fn` of `std/methods` is a builtin every program calls
    // unexported.
    let exported = (program.functions.iter()).filter(|f| f.exported || f.is_intrinsic);
    exported
        .map(|f| {
            let params = f
                .params
                .iter()
                .filter_map(|p| Some((&p.name, p.clause.as_ref()?)));
            let mut clauses: Vec<String> = params
                .flat_map(|(n, e)| conjuncts(e).map(move |c| format!("{n}: {c}")))
                .collect();
            clauses.extend(
                f.ret_clause
                    .iter()
                    .flat_map(conjuncts)
                    .map(|c| format!("{RESULT}{c}")),
            );
            Law {
                module: module.to_string(),
                name: f.name.clone(),
                clauses,
                line: f.line,
            }
        })
        .collect()
}

/// The `&&` operands of `e`, spelled.
fn conjuncts(e: &Expr) -> impl Iterator<Item = String> + '_ {
    let mut out = Vec::new();
    crate::core::check::split(e, &mut out);
    out.into_iter().map(crate::core::check::spelled)
}

/// The rows of the lock text `text`.
pub fn read(text: &str) -> Vec<Law> {
    let rows = text.lines().filter(|l| !l.is_empty());
    rows.map(|l| {
        let mut cols = l.split('\t').map(str::to_string);
        Law {
            module: cols.next().unwrap_or_default(),
            name: cols.next().unwrap_or_default(),
            clauses: cols.collect(),
            line: 0,
        }
    })
    .collect()
}

/// The lock text of `laws`, in their order.
pub fn render(laws: &[Law]) -> String {
    let mut out = String::new();
    for l in laws {
        out.push_str(&l.module);
        for c in std::iter::once(&l.name).chain(&l.clauses) {
            out.push('\t');
            out.push_str(c);
        }
        out.push('\n');
    }
    out
}

/// The conjuncts `now` may not take from `locked`: each result conjunct
/// `locked` states and `now` does not, and each parameter conjunct `now`
/// states and `locked` does not. A function `now` lacks keeps no promise.
fn breaks<'a>(locked: &'a Law, now: Option<&'a Law>) -> impl Iterator<Item = &'a String> {
    let none: &[String] = &[];
    let now = now.map_or(none, |n| &n.clauses);
    let lost = (locked.clauses.iter()).filter(|c| c.starts_with(RESULT) && !now.contains(c));
    let gained = (now.iter()).filter(|c| !c.starts_with(RESULT) && !locked.clauses.contains(c));
    lost.chain(gained)
}

/// The refusals of the lock rows `locked` against the rows `now` the
/// modules state: the line of each, and its rule.
pub fn refused<'a>(locked: impl Iterator<Item = &'a Law>, now: &[Law]) -> Vec<(usize, Rule)> {
    let mut out = Vec::new();
    for l in locked {
        let at = now
            .iter()
            .find(|n| n.module == l.module && n.name == l.name);
        for c in breaks(l, at) {
            let name = l.name.as_str();
            let line = at.map_or(0, |n| n.line);
            out.push(match c.strip_prefix(RESULT) {
                Some(clause) => (line, rule!(LawLost, name, clause)),
                None => {
                    let (param, clause) = c.split_once(": ").unwrap_or(("", c));
                    (line, rule!(LawRequired, name, param, clause))
                }
            });
        }
    }
    out
}

/// The rows of every module under the std directory `dir`, by file name.
///
/// # Errors
///
/// A module that cannot be read, lexed or parsed, with its file name.
pub fn tree(dir: &std::path::Path) -> Result<Vec<Law>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "vyrn"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let why = |e: String| format!("{}: {e}", f.display());
        let text = std::fs::read_to_string(&f).map_err(|e| why(e.to_string()))?;
        let tokens = crate::lexer::lex(&text).map_err(|d| why(d.message))?;
        let program = crate::parser::parse(tokens).map_err(|d| why(d.message))?;
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        out.extend(stated(stem, &program));
    }
    Ok(out)
}

/// Writes the lock of the std directory `dir` from its modules, and
/// answers how many rows it holds. Without `accept` it writes nothing
/// where a module breaks a row ([`refused`]).
///
/// # Errors
///
/// [`tree`]'s, or each break as `dir/module.vyrn: sentence`.
pub fn record(dir: &std::path::Path, accept: bool) -> Result<usize, Vec<String>> {
    let now = tree(dir).map_err(|e| vec![e])?;
    let path = dir.join(LOCK);
    let locked = read(&std::fs::read_to_string(&path).unwrap_or_default());
    let breaks: Vec<String> = match accept {
        true => Vec::new(),
        false => (locked.iter())
            .flat_map(|l| {
                refused(std::iter::once(l), &now)
                    .into_iter()
                    .map(move |(_, r)| (l, r))
            })
            .map(|(l, r)| format!("{}/{}.vyrn: {}", dir.display(), l.module, r.render()))
            .collect(),
    };
    if !breaks.is_empty() {
        return Err(breaks);
    }
    std::fs::write(&path, render(&now)).map_err(|e| vec![format!("{}: {e}", path.display())])?;
    Ok(now.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn std_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std")
    }

    /// `std/laws.lock` holds every exported std function's clauses as std
    /// states them. `VYRN_PIN=write` records a new or stronger clause and
    /// refuses a weaker one, which `vyrn laws accept` records.
    #[test]
    fn the_laws_lock_records_std() {
        if std::env::var("VYRN_PIN").as_deref() == Ok("write") {
            record(&std_dir(), false).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        }
        let now = render(&tree(&std_dir()).expect("std parses"));
        let locked = std::fs::read_to_string(std_dir().join(LOCK)).unwrap_or_default();
        assert!(
            now == locked,
            "std/laws.lock is stale: run the test under VYRN_PIN=write"
        );
    }

    #[test]
    fn a_result_loses_and_a_parameter_gains() {
        let law = |clauses: &[&str]| Law {
            module: "m".into(),
            name: "f".into(),
            clauses: clauses.iter().map(|c| c.to_string()).collect(),
            line: 3,
        };
        let locked = [law(&["x: value >= 0", "-> value >= 0", "-> value < 9"])];
        let fine = [law(&["-> value >= 0", "-> value < 9", "-> value < 8"])];
        assert!(refused(locked.iter(), &fine).is_empty());
        let worse = [law(&["x: value >= 0", "x: value < 5", "-> value >= 0"])];
        let names: Vec<&str> = (refused(locked.iter(), &worse).iter())
            .map(|(_, r)| r.name())
            .collect();
        assert_eq!(names, ["LawLost", "LawRequired"]);
        assert_eq!(refused(locked.iter(), &[]).len(), 2);
        assert_eq!(read(&render(&locked))[0].clauses, locked[0].clauses);
    }
}
