//! The laws lock: the clauses a module's exported functions state, recorded
//! in a [`Book`], so that a promise to a caller outside the module only
//! strengthens. A result clause may gain conjuncts and a parameter clause
//! may lose them; the load refuses the rest ([`refused`]), and `vyrn laws
//! accept` records them ([`record`]). std's book is `std/laws.lock`; a
//! project's is its `vyrn.lock`, for the modules its manifest's `proved` key
//! names, and a load that emits or checks writes it ([`Book::update`]).
//!
//! One clause implies another where it holds each of the other's
//! conjuncts, spelled alike ([`crate::core::check::spelled`]). The test is
//! sound and incomplete: a clause rewritten into an equivalent one reads as
//! lost, and only `accept` records it.
//!
//! A row is one exported function: its module's path relative to the
//! book's directory without `.vyrn`, its name, then a column per conjunct,
//! `param: conjunct` or `-> conjunct`, in source order.
//! A function with no clause keeps a row, so a first parameter clause reads
//! as a stronger requirement, not as a new function.

use crate::ast::{BinOp, Expr, Function, Program};
use crate::rules::{rule, Rule};
use std::path::{Path, PathBuf};

/// std's lock's file name, in the directory of the modules it records.
pub const LOCK: &str = "laws.lock";

/// A lock of laws: its file and the prefix of a row in it.
pub struct Book {
    /// The lock file, slash-joined to its directory.
    pub path: String,
    /// Empty in `laws.lock`; `law:` in `vyrn.lock`, whose other lines are
    /// pins ([`crate::manifest::Lock`]) and stay as they are.
    prefix: &'static str,
}

/// The prefix of a law row in a project's `vyrn.lock`.
pub const ROW: &str = "law:";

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
    // unexported, and so is a member std/types/builtins gives a home's type.
    let exported = (program.functions.iter()).filter(|f| f.exported || f.is_intrinsic);
    let given: Vec<Function> =
        crate::prelude::home_built_in_methods(&program.intrinsic_types).collect();
    exported
        .chain(&given)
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
                    .as_deref()
                    .into_iter()
                    .flat_map(conjuncts)
                    .map(|c| format!("{RESULT}{c}")),
            );
            Law {
                module: module.to_string(),
                name: f.name.to_string(),
                clauses,
                line: f.line,
            }
        })
        .collect()
}

/// The `&&` operands of `e`, spelled. A comparison has one spelling whichever way it is
/// written: `value` first and a literal last, so `0 <= value < n` states the law that
/// `value >= 0 && value < n` states.
pub(crate) fn conjuncts(e: &Expr) -> impl Iterator<Item = String> + '_ {
    let mut out = Vec::new();
    crate::core::check::split(e, &mut out);
    out.into_iter().map(|e| {
        let Expr::Binary {
            op, lhs, rhs, line, ..
        } = e
        else {
            return crate::core::check::spelled(e);
        };
        let rank = |e: &Expr| match e {
            Expr::Var { name, .. } if name == "value" => 0,
            Expr::Int(..) => 2,
            Expr::Unary { expr, .. } if matches!(**expr, Expr::Int(..)) => 2,
            _ => 1,
        };
        let turned = match op {
            BinOp::Lt => BinOp::Gt,
            BinOp::LtEq => BinOp::GtEq,
            BinOp::Gt => BinOp::Lt,
            BinOp::GtEq => BinOp::LtEq,
            _ => return crate::core::check::spelled(e),
        };
        if rank(lhs) <= rank(rhs) {
            return crate::core::check::spelled(e);
        }
        crate::core::check::spelled(&Expr::Binary {
            op: turned,
            lhs: rhs.clone(),
            rhs: lhs.clone(),
            line: *line,
            id: crate::ast::Id::NEW,
        })
    })
}

impl Book {
    /// The std tree's book, in the std directory `dir`, empty for the
    /// working directory.
    pub fn std(dir: &str) -> Book {
        Book::of(dir, LOCK, "")
    }

    /// The book of the project whose manifest lies in `dir`.
    pub fn project(dir: &str) -> Book {
        Book::of(dir, "vyrn.lock", ROW)
    }

    fn of(dir: &str, file: &str, prefix: &'static str) -> Book {
        let path = match dir {
            "" => file.to_string(),
            dir => format!("{dir}/{file}"),
        };
        Book { path, prefix }
    }

    /// The lock's file name, which a refusal names.
    pub fn name(&self) -> &'static str {
        match self.prefix {
            "" => LOCK,
            _ => "vyrn.lock",
        }
    }

    /// The rows of the lock text `text`.
    pub fn read(&self, text: &str) -> Vec<Law> {
        let rows = text.lines().filter_map(|l| l.strip_prefix(self.prefix));
        rows.filter(|l| !l.is_empty())
            .map(|l| {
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
    pub fn render(&self, laws: &[Law]) -> String {
        let mut out = String::new();
        for l in laws {
            out.push_str(self.prefix);
            out.push_str(&l.module);
            for c in std::iter::once(&l.name).chain(&l.clauses) {
                out.push('\t');
                out.push_str(c);
            }
            out.push('\n');
        }
        out
    }

    /// Writes the rows `rows` makes of the lock's rows as they are now,
    /// under the project's file lock. Every line that is no row stays first.
    fn write(&self, rows: impl FnOnce(Vec<Law>) -> Vec<Law>) -> Result<(), String> {
        let path = Path::new(&self.path);
        let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
        let _held = crate::manifest::lock_project_files(dir.unwrap_or(Path::new(".")))?;
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let mut out: String = (text.lines())
            .filter(|l| !l.starts_with(self.prefix))
            .flat_map(|l| [l, "\n"])
            .collect();
        out.push_str(&self.render(&rows(self.read(&text))));
        let why = |e: std::io::Error| format!("{}: {e}", self.path);
        crate::manifest::write_whole(path, out.as_bytes()).map_err(why)
    }

    /// Records `now`, the rows `module` states, in place of its locked
    /// ones, or after every row where it has none.
    ///
    /// # Errors
    ///
    /// The lock cannot be read, locked or written.
    pub fn update(&self, module: &str, now: Vec<Law>) -> Result<(), String> {
        self.write(|mut rows| {
            let at = rows.iter().position(|l| l.module == module);
            rows.retain(|l| l.module != module);
            let at = at.unwrap_or(rows.len());
            rows.splice(at..at, now);
            rows
        })
    }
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
pub fn refused<'a>(
    locked: impl Iterator<Item = &'a Law>,
    now: &[Law],
    lock: &str,
) -> Vec<(usize, Rule)> {
    let mut out = Vec::new();
    for l in locked {
        let at = now
            .iter()
            .find(|n| n.module == l.module && n.name == l.name);
        for c in breaks(l, at) {
            let name = l.name.as_str();
            let line = at.map_or(0, |n| n.line);
            out.push(match c.strip_prefix(RESULT) {
                Some(clause) => (line, rule!(LawLost, name, clause, lock)),
                None => {
                    let (param, clause) = c.split_once(": ").unwrap_or(("", c));
                    (line, rule!(LawRequired, name, param, clause, lock))
                }
            });
        }
    }
    out
}

/// std's modules: each `.vyrn` file under the std directory `dir`, in the order of
/// the paths, with its path below `dir` without the extension, as an import names it.
///
/// # Errors
///
/// A directory cannot be read.
pub fn std_modules(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = Vec::new();
    let mut folders = vec![(String::new(), dir.to_path_buf())];
    while let Some((prefix, folder)) = folders.pop() {
        let entries =
            std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for path in entries.filter_map(|e| Some(e.ok()?.path())) {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_dir() {
                folders.push((format!("{prefix}{name}/"), path));
            } else if let Some(stem) = name.strip_suffix(".vyrn") {
                out.push((format!("{prefix}{stem}"), path));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}

/// The rows the modules `modules` state, each a name and its file.
///
/// # Errors
///
/// A module that cannot be read, lexed or parsed, with its file name.
pub fn tree(modules: &[(String, PathBuf)]) -> Result<Vec<Law>, String> {
    let mut out = Vec::new();
    for (module, f) in modules {
        let why = |e: String| format!("{}: {e}", f.display());
        let text = std::fs::read_to_string(f).map_err(|e| why(e.to_string()))?;
        let tokens = crate::lexer::lex(&text).map_err(|d| why(d.message))?;
        let program = crate::parser::parse(tokens).map_err(|d| why(d.message))?;
        out.extend(stated(module, &program));
    }
    Ok(out)
}

/// Writes `book` from the modules `modules` ([`tree`]), and answers how
/// many rows it holds. Without `accept` it writes nothing where a module
/// breaks a row ([`refused`]).
///
/// # Errors
///
/// [`tree`]'s, or each break as `dir/module.vyrn: sentence`.
pub fn record(
    book: &Book,
    modules: &[(String, PathBuf)],
    accept: bool,
) -> Result<usize, Vec<String>> {
    let now = tree(modules).map_err(|e| vec![e])?;
    let locked = book.read(&std::fs::read_to_string(&book.path).unwrap_or_default());
    let dir = Path::new(&book.path).parent().unwrap_or(Path::new("."));
    let breaks: Vec<String> = match accept {
        true => Vec::new(),
        false => (locked.iter())
            .flat_map(|l| {
                refused(std::iter::once(l), &now, book.name())
                    .into_iter()
                    .map(move |(_, r)| (l, r))
            })
            .map(|(l, r)| format!("{}/{}.vyrn: {}", dir.display(), l.module, r.render()))
            .collect(),
    };
    if !breaks.is_empty() {
        return Err(breaks);
    }
    let rows = now.len();
    book.write(|_| now).map_err(|e| vec![e])?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn std_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std")
    }

    /// `std/laws.lock` holds every exported std function's clauses as std
    /// states them. `VYRN_PIN=write` records a new or stronger clause and
    /// refuses a weaker one, which `vyrn laws accept` records.
    #[test]
    fn the_laws_lock_records_std() {
        let book = Book::std(&std_dir().to_string_lossy());
        let modules = std_modules(&std_dir()).expect("std reads");
        if std::env::var("VYRN_PIN").as_deref() == Ok("write") {
            record(&book, &modules, false).unwrap_or_else(|e| panic!("{}", e.join("\n")));
        }
        let now = book.render(&tree(&modules).expect("std parses"));
        let locked = std::fs::read_to_string(&book.path).unwrap_or_default();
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
        assert!(refused(locked.iter(), &fine, LOCK).is_empty());
        let worse = [law(&["x: value >= 0", "x: value < 5", "-> value >= 0"])];
        let names: Vec<&str> = (refused(locked.iter(), &worse, LOCK).iter())
            .map(|(_, r)| r.name())
            .collect();
        assert_eq!(names, ["LawLost", "LawRequired"]);
        assert_eq!(refused(locked.iter(), &[], LOCK).len(), 2);
        let book = Book::project("");
        let text = format!(
            "tool:x	u	h
{}",
            book.render(&locked)
        );
        assert_eq!(book.read(&text), locked.map(|l| Law { line: 0, ..l }));
    }
}
