//! `vyrn test --coverage`: which lines the tests ran, per source file.
//!
//! The counts come from the module's own counters (`Module::count_lines`), so a line
//! counts where the emitted program has code for it. A function with no code, a generic
//! no test calls or `main`, takes its lines from the source.

use super::*;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use vyrn_frontend::ast::{Block, Expr, Function, Program, Stmt, Type};
use vyrn_frontend::bodies::is_door;

/// What the tests ran of each file, by its path.
#[derive(Default)]
pub(super) struct Coverage(BTreeMap<String, Covered>);

/// What ran of one file.
#[derive(Default)]
struct Covered {
    /// How often each function was entered, by its line and name.
    fns: BTreeMap<(u32, String), u64>,
    lines: BTreeMap<u32, u64>,
}

impl Covered {
    /// Adds what one instance of a function ran.
    fn add(&mut self, line: u32, name: &str, rows: &[(u32, u64)]) {
        let entered = rows.first().map_or(0, |r| r.1);
        *self.fns.entry((line, name.to_string())).or_default() += entered;
        self.add_lines(rows);
    }

    /// A line with several counters ran as often as the one that ran most.
    fn add_lines(&mut self, rows: &[(u32, u64)]) {
        let mut most: BTreeMap<u32, u64> = BTreeMap::new();
        for (line, n) in rows {
            let m = most.entry(*line).or_default();
            *m = (*m).max(*n);
        }
        for (line, n) in most {
            *self.lines.entry(line).or_default() += n;
        }
    }

    fn add_unrun(&mut self, f: &Function) {
        let Some(body) = f.body.written().filter(|_| runs(f)) else {
            return;
        };
        let mut lines = Vec::new();
        source_lines(body, &mut lines);
        let rows: Vec<(u32, u64)> = lines.into_iter().map(|l| (l, 0)).collect();
        // One that only holds an expression, or a host's function, has nothing to count.
        if !rows.is_empty() {
            self.add(f.line as u32, &f.name, &rows);
        }
    }
}

/// Whether `f` is source that runs in the program: not a generator, which runs in the
/// compiler, and not a proposition.
fn runs(f: &Function) -> bool {
    f.line > 0 && !f.is_gen && f.ret != Type::PROP
}

/// The lines of `b`'s statements. An `if` over a name has no code of its own, so the
/// emitter counts no line for it either.
fn source_lines(b: &Block, out: &mut Vec<u32>) {
    for s in &b.stmts {
        if !matches!(
            s,
            Stmt::If {
                cond: Expr::Var { .. },
                ..
            } | Stmt::Region { .. }
        ) {
            out.push(s.line() as u32);
        }
        match s {
            Stmt::If {
                then_block,
                else_block,
                ..
            } => {
                source_lines(then_block, out);
                else_block.iter().for_each(|b| source_lines(b, out));
            }
            Stmt::While { body, .. } | Stmt::ForIn { body, .. } | Stmt::Region { body, .. } => {
                source_lines(body, out)
            }
            _ => {}
        }
    }
    // A literal in a statement's place has no line.
    out.retain(|l| *l > 0);
}

/// `part` of `whole` in percent; an empty whole is covered.
fn percent(part: usize, whole: usize) -> f64 {
    match whole {
        0 => 100.0,
        n => 100.0 * part as f64 / n as f64,
    }
}

fn hit<'a>(counts: impl Iterator<Item = &'a u64>) -> (usize, usize) {
    counts.fold((0, 0), |(hit, all), n| (hit + usize::from(*n > 0), all + 1))
}

/// `3-5,9`: the lines that never ran. A run of them goes on over the lines between
/// that hold no code, and ends with its function.
fn missed(c: &Covered) -> String {
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut open = false;
    for (line, n) in &c.lines {
        let starts = |from: u32| c.fns.keys().any(|(f, _)| (from + 1..=*line).contains(f));
        match (n, out.last_mut()) {
            (0, Some(last)) if open && !starts(last.1) => last.1 = *line,
            (0, _) => out.push((*line, *line)),
            _ => {}
        }
        open = *n == 0;
    }
    let spans = out.iter().map(|(a, b)| match a == b {
        true => a.to_string(),
        false => format!("{a}-{b}"),
    });
    spans.collect::<Vec<_>>().join(",")
}

impl Coverage {
    /// Reads `counts` ([`wasmrun::Resident::line_counts`]) of the tests of `program`, whose
    /// root file is `root`. A door, a test's body, is left out, and so is a file that is not
    /// the project's: std, a generated module or one under a directory [`files_under`] skips.
    /// `main` is the root's own, which no test runs.
    pub(super) fn read(
        program: &Program,
        main: Option<&Function>,
        root: &str,
        counts: Vec<(String, Vec<(u32, u64)>)>,
    ) -> Coverage {
        let own = owned(root);
        let mut rows: QuickMap<&str, Vec<&[(u32, u64)]>> = QuickMap::default();
        let mut inner: QuickMap<&str, Vec<&[(u32, u64)]>> = QuickMap::default();
        for (name, lines) in &counts {
            let of = counted(name);
            let to = match name.starts_with(LAMBDA) {
                true => &mut inner,
                false => &mut rows,
            };
            to.entry(of).or_default().push(lines);
        }
        let mut out = Coverage::default();
        for f in program.functions.iter().chain(main) {
            let file = f.module.as_ref().map_or(root, |m| m.as_str());
            if !own(file) || !runs(f) || f.name.contains('@') || is_door(&f.name) {
                continue;
            }
            let covered = out.0.entry(shown(file)).or_default();
            let Some(rows) = rows.get(f.name.as_str()) else {
                covered.add_unrun(f);
                continue;
            };
            let name = program.spellings.written(&f.name);
            rows.iter()
                .for_each(|r| covered.add(f.line as u32, name, r));
            for r in inner.get(f.name.as_str()).into_iter().flatten() {
                covered.add_lines(r);
            }
        }
        // A file may hold nothing but tests.
        out.0.retain(|_, c| !c.fns.is_empty());
        out
    }

    /// Adds every function of `file`, which no test loads.
    pub(super) fn add_unloaded(&mut self, file: &str) {
        let name = shown(file);
        if self.0.contains_key(&name) {
            return;
        }
        let src = std::fs::read_to_string(file).unwrap_or_default();
        let Ok(tokens) = vyrn_frontend::lexer::lex(&src) else {
            return;
        };
        let program = vyrn_frontend::parser::parse_accum(tokens).0;
        let mut covered = Covered::default();
        let methods = program.impls.iter().flat_map(|i| &i.methods);
        for f in program.functions.iter().chain(methods) {
            covered.add_unrun(f);
        }
        if !covered.fns.is_empty() {
            self.0.insert(name, covered);
        }
    }

    pub(super) fn merge(&mut self, other: Coverage) {
        for (file, c) in other.0 {
            let to = self.0.entry(file).or_default();
            for (k, n) in c.fns {
                *to.fns.entry(k).or_default() += n;
            }
            for (k, n) in c.lines {
                *to.lines.entry(k).or_default() += n;
            }
        }
    }

    /// How much of every line ran, in percent.
    pub(super) fn percent(&self) -> f64 {
        let (hit, all) = hit(self.0.values().flat_map(|c| c.lines.values()));
        percent(hit, all)
    }

    /// The table `--coverage` prints: a row per file and one over them all.
    pub(super) fn table(&self) -> String {
        let row = |name: &str, fns: (usize, usize), lines: (usize, usize), missed: String| {
            let of = |(a, b)| format!("{:.1}", percent(a, b));
            [name.to_string(), of(fns), of(lines), missed]
        };
        let all = |of: fn(&Covered) -> (usize, usize)| {
            (self.0.values().map(of)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        };
        let fns = |c: &Covered| hit(c.fns.values());
        let lines = |c: &Covered| hit(c.lines.values());
        let mut rows = vec![["file", "% functions", "% lines", "lines not run"].map(String::from)];
        for (file, c) in &self.0 {
            rows.push(row(file, fns(c), lines(c), missed(c)));
        }
        rows.push(row("all files", all(fns), all(lines), String::new()));
        let wide = |k: usize| rows.iter().map(|r| r[k].len()).max().unwrap_or(0);
        let (a, b, c) = (wide(0), wide(1), wide(2));
        let mut out = String::new();
        for [file, fns, lines, missed] in &rows {
            let line = format!("{file:a$}  {fns:>b$}  {lines:>c$}  {missed}");
            let _ = writeln!(out, "{}", line.trim_end());
        }
        out
    }

    /// The LCOV tracefile that editors and coverage services read.
    pub(super) fn lcov(&self) -> String {
        let mut out = String::new();
        for (file, c) in &self.0 {
            let _ = writeln!(out, "TN:\nSF:{file}");
            for (line, name) in c.fns.keys() {
                let _ = writeln!(out, "FN:{line},{name}");
            }
            for ((_, name), n) in &c.fns {
                let _ = writeln!(out, "FNDA:{n},{name}");
            }
            let (ran, all) = hit(c.fns.values());
            let _ = writeln!(out, "FNF:{all}\nFNH:{ran}");
            for (line, n) in &c.lines {
                let _ = writeln!(out, "DA:{line},{n}");
            }
            let (ran, all) = hit(c.lines.values());
            let _ = writeln!(out, "LF:{all}\nLH:{ran}\nend_of_record");
        }
        out
    }

    /// Reads [`Coverage::lcov`] back.
    pub(super) fn read_lcov(text: &str) -> Coverage {
        let mut out = Coverage::default();
        let mut file = String::new();
        let mut at: QuickMap<&str, u32> = QuickMap::default();
        for line in text.lines() {
            let Some((key, rest)) = line.split_once(':') else {
                continue;
            };
            if key == "SF" {
                (file, at) = (rest.to_string(), QuickMap::default());
                continue;
            }
            let Some((n, rest)) = rest.split_once(',') else {
                continue;
            };
            let c = out.0.entry(file.clone()).or_default();
            match key {
                "FN" => {
                    at.insert(rest, n.parse().unwrap_or(0));
                }
                "FNDA" => {
                    let line = at.get(rest).copied().unwrap_or(0);
                    c.fns
                        .insert((line, rest.to_string()), n.parse().unwrap_or(0));
                }
                "DA" => {
                    c.lines
                        .insert(n.parse().unwrap_or(0), rest.parse().unwrap_or(0));
                }
                _ => {}
            }
        }
        out
    }
}

/// Whether a file is of the project whose file `root` is tested: no dependency, and of std only
/// where `root` is.
fn owned(root: &str) -> impl Fn(&str) -> bool {
    let std = std_root();
    let in_std = move |f: &str| std.as_deref().is_some_and(|s| f.starts_with(s));
    let std_too = in_std(&absolute(root));
    move |f| {
        let skipped = f
            .split('/')
            .any(|part| vyrn_frontend::manifest::NO_SOURCE.contains(&part));
        !skipped
            && (std_too || !in_std(f))
            && vyrn_frontend::loader::generated_importer(f).is_none()
    }
}

/// The name in the program of the function that the counters call `name`.
fn counted(name: &str) -> &str {
    let of = name.trim_start_matches(LAMBDA);
    vyrn_frontend::ast::full_name(of).unwrap_or(of)
}

/// The text of each file of the project ([`owned`]) that `program` has a function of, and of
/// `root`.
pub(super) fn own_sources(program: &Program, root: &str) -> Vec<String> {
    let own = owned(root);
    let modules = program.functions.iter().filter_map(|f| f.module.as_ref());
    let files: std::collections::BTreeSet<&str> = (modules.map(|m| m.as_str()))
        .filter(|f| own(f))
        .chain([root])
        .collect();
    let text = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
    files.into_iter().map(text).collect()
}

/// For each counter that `rows` names, whether it counts a line of the project's own code
/// ([`owned`]).
pub(super) fn own_lines(program: &Program, root: &str, rows: &str) -> Vec<bool> {
    let own = owned(root);
    let mut of: QuickMap<&str, bool> = QuickMap::default();
    for f in &program.functions {
        let file = f.module.as_ref().map_or(root, |m| m.as_str());
        of.insert(f.name.as_str(), own(file));
    }
    let mut out = Vec::new();
    for row in rows.lines() {
        let mut fields = row.split('\t');
        let name = counted(fields.next().unwrap_or_default());
        let is = of.get(name).copied().unwrap_or(false);
        out.extend(fields.map(|_| is));
    }
    out
}

/// How the emitter names a lambda's body, before the function that holds it.
const LAMBDA: &str = "@lambda ";

/// `file` from the working directory where it is under it, so the paths of every run of
/// a project agree.
fn shown(file: &str) -> String {
    let cwd = std::env::current_dir().map_or(String::new(), |d| d.to_string_lossy().into_owned());
    rel_to(&absolute(file), &absolute(&cwd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missed_run_goes_on_over_lines_with_no_code_to_its_functions_end() {
        let mut c = Covered::default();
        c.add(1, "f", &[(2, 1), (3, 0), (5, 0), (6, 2), (9, 0)]);
        c.add(11, "g", &[(12, 0)]);
        assert_eq!(missed(&c), "3-5,9,12");
    }

    #[test]
    fn a_tracefile_reads_back_as_it_was() {
        let mut one = Covered::default();
        one.add(1, "f", &[(2, 3), (3, 0), (2, 4)]);
        one.add(9, "g", &[]);
        let mut all = Coverage([("a.vyrn".to_string(), one)].into_iter().collect());
        let text = all.lcov();
        assert_eq!(
            text,
            "TN:\nSF:a.vyrn\nFN:1,f\nFN:9,g\nFNDA:3,f\nFNDA:0,g\nFNF:2\nFNH:1\n\
             DA:2,4\nDA:3,0\nLF:2\nLH:1\nend_of_record\n"
        );
        all.merge(Coverage::read_lcov(&text));
        assert!(all.lcov().contains("FNDA:6,f\n") && all.lcov().contains("DA:2,8\n"));
    }
}
