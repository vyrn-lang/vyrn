//! What a profiled run measured: a call tree and per-line rows, each with a value per metric.
//!
//! [`METRICS`] is the one list of what a run can measure. A reader takes a metric's name, unit
//! and gloss from the profile itself, so an instrument that measures something else adds a row
//! there and changes no report.
//!
//! [`save`] keeps the last run of each root as JSON in [`vyrn_frontend::manifest::profile_dir`],
//! named by the hash of the root's canonical path. The file's `stamp` hashes the root's source
//! and every module it imports, so an edit to any of them makes the run stale. A run that counts
//! and a run that samples the same source with the same arguments share the file ([`merge`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use vyrn_frontend::codec::escape_into;
use vyrn_frontend::hash::{sha256_hex, QuickMap};
use vyrn_frontend::schema::{parse_json, Json};

/// What a run can measure: the name, the unit ([`Unit::of`] reads it) and the gloss.
pub const METRICS: &[(&str, &str, &str)] = &[
    ("time", "ns", "wall time, sampled"),
    (
        "operations",
        "1",
        "wasm instructions executed, as wasmtime's fuel meter counts them",
    ),
    ("calls", "1", "calls received"),
    ("blocks", "1", "heap blocks made"),
    ("bytes", "bytes", "heap bytes made"),
    ("freed", "1", "heap blocks freed"),
    ("live", "bytes", "heap bytes live at exit"),
];

/// How a value of a metric reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Count,
    Bytes,
    Nanos,
}

impl Unit {
    /// The unit a metric's row names; `1`, as any other word, is a count.
    pub fn of(word: &str) -> Unit {
        match word {
            "ns" => Unit::Nanos,
            "bytes" => Unit::Bytes,
            _ => Unit::Count,
        }
    }

    /// `v` for a reader: nanoseconds as milliseconds, anything else with a comma between
    /// thousands.
    pub fn text(self, v: u64) -> String {
        match self {
            Unit::Nanos => format!("{}.{:02} ms", group(v / 1_000_000), v / 10_000 % 100),
            Unit::Count | Unit::Bytes => group(v),
        }
    }
}

/// `n` with a comma between thousands.
pub fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `part` of `whole` in percent, with one digit after the point.
pub fn share(part: u64, whole: u64) -> String {
    let tenths = (part as u128 * 1000 + whole as u128 / 2) / u128::from(whole.max(1));
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// A value per metric of the profile's own list.
pub type Values = Vec<u64>;

#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    pub name: String,
    pub unit: String,
    pub about: String,
}

/// A function that ran. `file` and `line` are where it is declared; a function the compiler
/// wrote has no file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Func {
    pub name: String,
    pub file: Option<String>,
    pub line: u32,
}

/// One call path. `own` is what the function's own body did there, callees left out. A caller
/// comes before its callees, and no function is above itself: a recursion counts at the path
/// that entered it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub func: usize,
    pub caller: Option<usize>,
    pub own: Values,
}

/// What a run did at one line of `func`. `what` tells two rows of a line apart and is an
/// allocating row's verb; `text` says it to a reader.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub func: usize,
    pub line: u32,
    pub what: String,
    pub text: String,
    pub own: Values,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub stamp: String,
    pub root: String,
    pub args: Vec<String>,
    pub metrics: Vec<Metric>,
    /// Facts of the whole run that no path or line has a share of, such as the most bytes live
    /// at once.
    pub run: Vec<(String, u64)>,
    pub funcs: Vec<Func>,
    pub nodes: Vec<Node>,
    pub lines: Vec<Line>,
}

impl Profile {
    /// An empty profile of `metrics`, each a name of [`METRICS`].
    pub fn new(metrics: &[&str]) -> Profile {
        let row = |name: &&str| {
            let (name, unit, about) = METRICS.iter().find(|m| m.0 == *name)?;
            Some(Metric {
                name: name.to_string(),
                unit: unit.to_string(),
                about: about.to_string(),
            })
        };
        Profile {
            metrics: metrics.iter().filter_map(row).collect(),
            ..Default::default()
        }
    }

    /// The position of the metric `name`.
    pub fn metric(&self, name: &str) -> Option<usize> {
        self.metrics.iter().position(|m| m.name == name)
    }

    /// The metric a report ranks by when nobody names one: the first of [`METRICS`] that is not
    /// zero in `values`, or the first the run has.
    pub fn leading(&self, values: &Values) -> Option<usize> {
        let mut has = METRICS.iter().filter_map(|m| self.metric(m.0));
        let first = has.clone().next();
        has.find(|&m| values[m] > 0).or(first)
    }

    /// The position of `func`, added when it is new.
    pub fn func(&mut self, func: Func) -> usize {
        match self.funcs.iter().position(|f| *f == func) {
            Some(at) => at,
            None => {
                self.funcs.push(func);
                self.funcs.len() - 1
            }
        }
    }

    /// Counts each function `whole` gives a name as part of the function of that name, whose
    /// call is one call however many of the two ran.
    pub fn fold(&mut self, whole: &dyn Fn(&str) -> Option<String>) {
        let short: Vec<Option<String>> = self.funcs.iter().map(|f| whole(&f.name)).collect();
        if short.iter().all(Option::is_none) {
            return;
        }
        let calls = self.metric("calls");
        let old = std::mem::take(&mut self.funcs);
        let funcs: Vec<usize> = (old.into_iter().zip(&short))
            .map(|(f, s)| {
                let name = s.clone().unwrap_or(f.name);
                self.func(Func { name, ..f })
            })
            .collect();
        let mut placed: Vec<usize> = Vec::with_capacity(self.nodes.len());
        for mut n in std::mem::take(&mut self.nodes) {
            if let (Some(_), Some(m)) = (&short[n.func], calls) {
                n.own[m] = 0;
            }
            (n.func, n.caller) = (funcs[n.func], n.caller.map(|c| placed[c]));
            let mut above = n.caller;
            while let Some(a) = above.filter(|&a| self.nodes[a].func != n.func) {
                above = self.nodes[a].caller;
            }
            match above {
                Some(a) => add(&mut self.nodes[a].own, &n.own),
                None => self.nodes.push(n),
            }
            placed.push(above.unwrap_or(self.nodes.len() - 1));
        }
        for l in &mut self.lines {
            l.func = funcs[l.func];
        }
    }

    /// What each node and everything it called did.
    pub fn totals(&self) -> Vec<Values> {
        let mut out: Vec<Values> = self.nodes.iter().map(|n| n.own.clone()).collect();
        // A callee comes after its caller, so each is complete before it is added.
        for (k, n) in self.nodes.iter().enumerate().rev() {
            if let Some(up) = n.caller {
                let (head, tail) = out.split_at_mut(k);
                add(&mut head[up], &tail[0]);
            }
        }
        out
    }

    /// What the whole run did.
    pub fn whole(&self) -> Values {
        let mut out = vec![0; self.metrics.len()];
        for n in &self.nodes {
            add(&mut out, &n.own);
        }
        // A metric only the lines carry.
        for m in 0..out.len() {
            if out[m] == 0 {
                out[m] = self.lines.iter().map(|l| l.own[m]).sum();
            }
        }
        out
    }

    /// Per function, what its own bodies did and what they and their callees did. No function
    /// is above itself in the tree, so no total counts a call twice.
    pub fn by_func(&self) -> Vec<(Values, Values)> {
        let none = vec![0; self.metrics.len()];
        let mut out = vec![(none.clone(), none); self.funcs.len()];
        for (n, total) in self.nodes.iter().zip(self.totals()) {
            add(&mut out[n.func].0, &n.own);
            add(&mut out[n.func].1, &total);
        }
        out
    }

    /// The counts `(blocks, bytes, freed, live)` of each allocating line, by function name, line
    /// and verb.
    pub fn sites(&self) -> Sites {
        let at = ["blocks", "bytes", "freed", "live"].map(|m| self.metric(m));
        let mut out = Sites::new();
        for l in self.lines.iter().filter(|l| !l.what.is_empty()) {
            let key = (self.funcs[l.func].name.clone(), l.line, l.what.clone());
            let row = out.entry(key).or_default();
            for (v, m) in row.iter_mut().zip(at) {
                *v += m.map_or(0, |m| l.own[m]);
            }
        }
        out
    }

    /// Adds what `old` measured and this run did not.
    fn merge(&mut self, old: Profile) {
        let kept: Vec<usize> = (0..old.metrics.len())
            .filter(|&m| self.metric(&old.metrics[m].name).is_none())
            .collect();
        let base = self.metrics.len();
        self.metrics
            .extend(kept.iter().map(|&m| old.metrics[m].clone()));
        let width = self.metrics.len();
        for own in (self.nodes.iter_mut().map(|n| &mut n.own))
            .chain(self.lines.iter_mut().map(|l| &mut l.own))
        {
            own.resize(width, 0);
        }
        let put = |own: &mut Values, from: &Values| {
            for (k, &m) in kept.iter().enumerate() {
                own[base + k] += from[m];
            }
        };
        let funcs: Vec<usize> = old.funcs.into_iter().map(|f| self.func(f)).collect();
        let mut at: QuickMap<(Option<usize>, usize), usize> = (self.nodes.iter().enumerate())
            .map(|(k, n)| ((n.caller, n.func), k))
            .collect();
        let mut placed = Vec::with_capacity(old.nodes.len());
        for n in old.nodes {
            let (func, caller) = (funcs[n.func], n.caller.map(|c| placed[c]));
            let k = *at.entry((caller, func)).or_insert_with(|| {
                self.nodes.push(Node {
                    func,
                    caller,
                    own: vec![0; width],
                });
                self.nodes.len() - 1
            });
            placed.push(k);
            put(&mut self.nodes[k].own, &n.own);
        }
        for l in old.lines {
            let func = funcs[l.func];
            let same = |x: &Line| (x.func, x.line, &x.what) == (func, l.line, &l.what);
            let k = self.lines.iter().position(same).unwrap_or_else(|| {
                self.lines.push(Line {
                    func,
                    own: vec![0; width],
                    ..l.clone()
                });
                self.lines.len() - 1
            });
            put(&mut self.lines[k].own, &l.own);
        }
        for (name, v) in old.run {
            if !self.run.iter().any(|r| r.0 == name) {
                self.run.push((name, v));
            }
        }
    }

    /// The profile as one JSON document, a row to a line. A value that is absent is 0. Each
    /// function carries its `total` too, which [`Profile::parse`] does not read.
    pub fn json(&self) -> String {
        let values = |own: &Values| {
            let row =
                |(m, v): (&Metric, &u64)| (*v > 0).then(|| format!("{}: {v}", quote(&m.name)));
            let rows: Vec<String> = self.metrics.iter().zip(own).filter_map(row).collect();
            format!("{{{}}}", rows.join(", "))
        };
        let list = |rows: Vec<String>| match rows.is_empty() {
            true => "[]".to_string(),
            false => format!("[\n  {}\n ]", rows.join(",\n  ")),
        };
        let metrics = (self.metrics.iter())
            .map(|m| {
                let (name, unit, about) = (quote(&m.name), quote(&m.unit), quote(&m.about));
                format!("{{\"name\": {name}, \"unit\": {unit}, \"about\": {about}}}")
            })
            .collect();
        let functions = (self.funcs.iter().zip(self.by_func()))
            .map(|(f, (own, total))| {
                format!(
                    "{{\"name\": {}, \"file\": {}, \"line\": {}, \"self\": {}, \"total\": {}}}",
                    quote(&f.name),
                    f.file.as_ref().map_or("null".to_string(), |f| quote(f)),
                    f.line,
                    values(&own),
                    values(&total),
                )
            })
            .collect();
        let paths = (self.nodes.iter())
            .map(|n| {
                let caller = n.caller.map_or("null".to_string(), |c| c.to_string());
                let own = values(&n.own);
                format!(
                    "{{\"function\": {}, \"caller\": {caller}, \"self\": {own}}}",
                    n.func
                )
            })
            .collect();
        let lines = (self.lines.iter())
            .map(|l| {
                format!(
                    "{{\"function\": {}, \"line\": {}, \"what\": {}, \"detail\": {}, \"self\": {}}}",
                    l.func,
                    l.line,
                    quote(&l.what),
                    quote(&l.text),
                    values(&l.own),
                )
            })
            .collect();
        let args: Vec<String> = self.args.iter().map(|a| quote(a)).collect();
        let run: Vec<String> = (self.run.iter())
            .map(|(name, v)| format!("{}: {v}", quote(name)))
            .collect();
        format!(
            "{{\"stamp\": {},\n \"root\": {},\n \"args\": [{}],\n \"run\": {{{}}},\n \
             \"metrics\": {},\n \"functions\": {},\n \"paths\": {},\n \"lines\": {}}}\n",
            quote(&self.stamp),
            quote(&self.root),
            args.join(", "),
            run.join(", "),
            list(metrics),
            list(functions),
            list(paths),
            list(lines),
        )
    }

    /// Reads what [`Profile::json`] wrote.
    ///
    /// # Errors
    ///
    /// Text that is not JSON, a missing field, or a row that names a function or caller the
    /// document does not hold.
    pub fn parse(text: &str) -> Result<Profile, String> {
        let doc = parse_json(text)?;
        let rows = |key: &str| match doc.get(key) {
            Some(Json::Arr(rows)) => Ok(rows),
            _ => Err(format!("no `{key}`")),
        };
        let word = |row: &Json, key: &str| {
            let found = row.get(key).and_then(Json::as_str);
            found
                .map(str::to_string)
                .ok_or_else(|| format!("no `{key}`"))
        };
        let number = |row: &Json, key: &str| match row.get(key) {
            Some(Json::Num(n)) if *n >= 0.0 => Ok(*n as u64),
            _ => Err(format!("no `{key}`")),
        };
        let metrics = (rows("metrics")?.iter())
            .map(|m| {
                Ok(Metric {
                    name: word(m, "name")?,
                    unit: word(m, "unit")?,
                    about: word(m, "about")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let own = |row: &Json| -> Result<Values, String> {
            let values = row.get("self").ok_or("no `self`")?;
            let value = |m: &Metric| match values.get(&m.name) {
                Some(_) => number(values, &m.name),
                None => Ok(0),
            };
            metrics.iter().map(value).collect()
        };
        let funcs = (rows("functions")?.iter())
            .map(|f| {
                Ok(Func {
                    name: word(f, "name")?,
                    file: f.get("file").and_then(Json::as_str).map(str::to_string),
                    line: number(f, "line")? as u32,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let func = |row: &Json| -> Result<usize, String> {
            let at = number(row, "function")? as usize;
            let known = at < funcs.len();
            known.then_some(at).ok_or(format!("no function {at}"))
        };
        let mut nodes = Vec::new();
        for (k, n) in rows("paths")?.iter().enumerate() {
            let caller = match n.get("caller") {
                Some(Json::Num(c)) if (*c as usize) < k => Some(*c as usize),
                Some(Json::Null) => None,
                _ => return Err(format!("path {k} names no earlier caller")),
            };
            nodes.push(Node {
                func: func(n)?,
                caller,
                own: own(n)?,
            });
        }
        let lines = (rows("lines")?.iter())
            .map(|l| {
                Ok(Line {
                    func: func(l)?,
                    line: number(l, "line")? as u32,
                    what: word(l, "what")?,
                    text: word(l, "detail")?,
                    own: own(l)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let run = match doc.get("run") {
            Some(run @ Json::Obj(facts)) => (facts.iter())
                .map(|(name, _)| Ok((name.clone(), number(run, name)?)))
                .collect::<Result<Vec<_>, String>>()?,
            _ => return Err("no `run`".to_string()),
        };
        let args = (rows("args")?.iter())
            .filter_map(|a| a.as_str().map(str::to_string))
            .collect();
        Ok(Profile {
            stamp: word(&doc, "stamp")?,
            root: word(&doc, "root")?,
            args,
            run,
            funcs,
            nodes,
            lines,
            metrics,
        })
    }
}

fn add(to: &mut [u64], from: &[u64]) {
    for (a, b) in to.iter_mut().zip(from) {
        *a += b;
    }
}

/// A JSON string literal, quotes included.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    escape_into(s, &mut out);
    out.push('"');
    out
}

/// The blocks and bytes a run made, the blocks it freed and the bytes live at exit, by
/// `(function, line, verb)`.
pub type Sites = BTreeMap<(String, u32, String), [u64; 4]>;

/// What [`load`] found for a root.
pub enum Found {
    /// The root has never run under `--profile`.
    Never,
    /// The source or an import changed since the run.
    Stale,
    Fresh(Profile),
}

/// What a saved profile must match to be fresh: `source` and the modules the program linked
/// ([`vyrn_frontend::ast::Program::module_hashes`]), each named by its real path, so the path a
/// command takes to a project does not matter.
pub fn stamp(source: &str, module_hashes: &BTreeMap<String, String>) -> String {
    let mut text = source.to_string();
    let modules: BTreeMap<String, &String> = (module_hashes.iter())
        .map(|(key, hash)| {
            // A generated module's key names the file that asked for it.
            let file = vyrn_frontend::loader::generated_importer(key).unwrap_or(key);
            (key.replace(file, &real(file)), hash)
        })
        .collect();
    for (module, hash) in modules {
        text.push_str(&format!("\n{module}={hash}"));
    }
    sha256_hex(text.as_bytes())
}

/// The path of `file` with no link and no `..`, or `file` itself where no such file exists.
fn real(file: &str) -> String {
    std::fs::canonicalize(file).map_or_else(
        |_| file.to_string(),
        |p| p.to_string_lossy().replace('\\', "/"),
    )
}

/// The file in `dir` that holds the last run of `root`.
fn file(dir: &Path, root: &str) -> PathBuf {
    dir.join(format!("{}.json", sha256_hex(real(root).as_bytes())))
}

/// Saves `profile` in `dir` as the last run of its root, with what the run it replaces measured
/// of the same source and arguments and this one did not. A failure is ignored: the profile is
/// optional.
pub fn save(dir: &Path, mut profile: Profile) {
    let file = file(dir, &profile.root);
    let old = std::fs::read_to_string(&file).map(|t| Profile::parse(&t));
    if let Ok(Ok(old)) = old {
        if old.stamp == profile.stamp && old.args == profile.args {
            profile.merge(old);
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let _ = vyrn_frontend::manifest::write_whole(&file, profile.json().as_bytes());
}

/// The last run of `root` whatever its stamp; `None` when there is none or it does not read.
pub fn last(root: &str) -> Option<Profile> {
    let dir = vyrn_frontend::manifest::profile_dir();
    Profile::parse(&std::fs::read_to_string(file(&dir, root)).ok()?).ok()
}

/// The last run of `root`, if its stamp is `stamp`.
pub fn load(root: &str, stamp: &str) -> Found {
    match last(root) {
        None => Found::Never,
        Some(p) if p.stamp != stamp => Found::Stale,
        Some(p) => Found::Fresh(p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(func: usize, caller: Option<usize>, own: &[u64]) -> Node {
        Node {
            func,
            caller,
            own: own.to_vec(),
        }
    }

    /// `main` calls `f` and `g`; `g` calls `f`.
    fn sample(metrics: &[&str], scale: u64) -> Profile {
        let mut p = Profile::new(metrics);
        for (k, name) in ["main", "f", "g"].iter().enumerate() {
            p.func(Func {
                name: name.to_string(),
                file: (k > 0).then(|| "a \"b\".vyrn".to_string()),
                line: k as u32,
            });
        }
        let own = |v: u64| vec![v * scale; metrics.len()];
        p.nodes = vec![
            node(0, None, &own(1)),
            node(1, Some(0), &own(2)),
            node(2, Some(0), &own(4)),
            node(1, Some(2), &own(8)),
        ];
        p
    }

    #[test]
    fn a_share_rounds_to_a_tenth_and_no_whole_is_no_share() {
        assert_eq!(share(1, 3), "33.3%");
        assert_eq!(share(2, 3), "66.7%");
        assert_eq!(share(0, 0), "0.0%");
    }

    #[test]
    fn a_total_holds_the_callees_on_every_path() {
        let p = sample(&["operations"], 1);
        let by: Vec<(u64, u64)> = (p.by_func().iter()).map(|(s, t)| (s[0], t[0])).collect();
        assert_eq!(by, [(1, 15), (10, 10), (4, 12)]);
        assert_eq!(p.whole(), [15]);
    }

    #[test]
    fn json_reads_back_what_it_wrote() {
        let mut p = sample(&["operations", "bytes"], 3);
        p.args = vec!["a\nb".to_string()];
        p.run = vec![("peak".to_string(), 7)];
        p.lines.push(Line {
            func: 1,
            line: 9,
            what: "copies".to_string(),
            text: "copies `x`".to_string(),
            own: vec![0, 5],
        });
        assert_eq!(Profile::parse(&p.json()), Ok(p));
        assert_eq!(
            Profile::parse(&Profile::default().json()),
            Ok(Profile::default())
        );
    }

    #[test]
    fn a_path_whose_caller_comes_later_is_refused() {
        let text = sample(&["calls"], 1)
            .json()
            .replace("\"caller\": 2", "\"caller\": 9");
        assert!(Profile::parse(&text).is_err());
    }

    #[test]
    fn a_merge_keeps_each_runs_own_metrics() {
        let mut new = sample(&["time"], 5);
        new.nodes.truncate(2);
        new.merge(sample(&["time", "calls"], 1));
        let own: Vec<&[u64]> = new.nodes.iter().map(|n| &n.own[..]).collect();
        assert_eq!(own, [&[5, 1][..], &[10, 2], &[0, 4], &[0, 8]]);
    }

    #[test]
    fn a_fold_counts_two_functions_as_one() {
        let mut p = Profile::new(&["time", "calls"]);
        for name in ["main", "f@1", "g", "f"] {
            p.func(Func {
                name: name.to_string(),
                file: None,
                line: 0,
            });
        }
        // `main` calls `f` by `f@1`, whose default calls `g`, and once more in full.
        p.nodes = vec![
            node(0, None, &[1, 1]),
            node(1, Some(0), &[2, 1]),
            node(2, Some(1), &[4, 1]),
            node(3, Some(1), &[8, 1]),
            node(3, Some(0), &[16, 1]),
        ];
        p.fold(&|f| f.strip_suffix("@1").map(str::to_string));
        let rows: Vec<(&str, u64, u64)> = (p.funcs.iter().zip(p.by_func()))
            .map(|(f, (own, _))| (f.name.as_str(), own[0], own[1]))
            .collect();
        assert_eq!(rows, [("main", 1, 1), ("f", 26, 2), ("g", 4, 1)]);
    }
}
