//! Reports of a [`Profile`]: what `vyrn run --profile` prints, and `vyrn profile`, which reads
//! the last run without running anything.
//!
//! Every report takes its metrics from the profile, so none names one.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use vyrn_lower::profile::{share, Func, Line, Profile, Unit, Values};

/// How many rows a table prints when nobody asks for more.
pub const ROWS: usize = 10;

/// A table: each column is right-aligned but the last, which is text.
struct Table {
    rows: Vec<Vec<String>>,
}

impl Table {
    fn new(head: Vec<String>) -> Table {
        Table { rows: vec![head] }
    }

    fn text(&self) -> String {
        let columns = self.rows[0].len();
        let width = |c: usize| {
            let cells = self.rows.iter().map(|r| r[c].chars().count());
            cells.max().unwrap_or(0)
        };
        let widths: Vec<usize> = (0..columns).map(width).collect();
        let mut out = String::new();
        for row in &self.rows {
            let mut line = String::new();
            for (c, cell) in row.iter().enumerate() {
                match c + 1 == columns {
                    true => line.push_str(cell),
                    false => line.push_str(&format!("{cell:>w$}  ", w = widths[c])),
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

fn unit(p: &Profile, m: usize) -> Unit {
    Unit::of(&p.metrics[m].unit)
}

/// `v` with the metric's name where its unit does not say what it is.
fn said(p: &Profile, m: usize, v: u64) -> String {
    match unit(p, m) {
        Unit::Nanos => unit(p, m).text(v),
        _ => format!("{} {}", unit(p, m).text(v), p.metrics[m].name),
    }
}

/// Where `f` is declared, as `file:line`; empty when the compiler wrote it.
fn place(f: &Func) -> String {
    f.file
        .as_ref()
        .map_or(String::new(), |file| format!("  {file}:{}", f.line))
}

/// The metrics some row of `rows` has a value for, but `but`.
fn used<'a>(p: &Profile, rows: impl Iterator<Item = &'a Values>, but: usize) -> Vec<usize> {
    let mut seen = vec![false; p.metrics.len()];
    for own in rows {
        (seen.iter_mut().zip(own)).for_each(|(s, v)| *s |= *v > 0);
    }
    (0..seen.len()).filter(|&m| seen[m] && m != but).collect()
}

/// The line under a table that left rows out.
fn rest(left: usize, what: &str) -> String {
    match left {
        0 => String::new(),
        n => format!("...  {n} more {what}\n"),
    }
}

/// The whole run: its totals, the functions and lines that did the most of metric `by`, and the
/// call tree.
pub fn report(p: &Profile, by: usize, rows: usize) -> String {
    let whole = p.whole();
    let mut facts: Vec<String> = (0..p.metrics.len())
        .filter(|&m| whole[m] > 0)
        .map(|m| said(p, m, whole[m]))
        .collect();
    let run = p.run.iter();
    facts.extend(run.map(|(name, v)| format!("{name} {}", Unit::Count.text(*v))));
    let mut out = format!("run: {}\n", facts.join("; "));
    if whole[by] == 0 {
        return out + &format!("the run measured no {}\n", p.metrics[by].name);
    }
    out += &format!("\n{}", functions(p, by, rows));
    out += &lines(p, by, rows, &|_| true);
    out += &format!("\n{}", tree(p, by, rows * 2));
    out
}

/// The functions whose own bodies did the most of `by`.
fn functions(p: &Profile, by: usize, rows: usize) -> String {
    let (whole, all) = (p.whole()[by], p.by_func());
    let mut order: Vec<usize> = (0..all.len()).filter(|&f| all[f].1[by] > 0).collect();
    order.sort_by_key(|&f| (Reverse(all[f].0[by]), Reverse(all[f].1[by]), &p.funcs[f]));
    let others = used(p, all.iter().map(|a| &a.0), by);
    let name = &p.metrics[by].name;
    let mut head = vec![
        name.clone(),
        "self".into(),
        "with callees".into(),
        "".into(),
    ];
    head.extend(others.iter().map(|&m| p.metrics[m].name.clone()));
    head.push("function".into());
    let mut table = Table::new(head);
    for &f in order.iter().take(rows) {
        let (own, total) = &all[f];
        let text = |v| unit(p, by).text(v);
        let mut row = vec![text(own[by]), share(own[by], whole)];
        row.extend([text(total[by]), share(total[by], whole)]);
        row.extend(others.iter().map(|&m| unit(p, m).text(own[m])));
        row.push(p.funcs[f].name.clone());
        table.rows.push(row);
    }
    table.text() + &rest(order.len().saturating_sub(rows), "functions")
}

/// The lines, of the functions `of` accepts, that did the most of `by`, or of the metric the
/// lines carry when they carry no `by`. Empty when there are none.
fn lines(p: &Profile, by: usize, rows: usize, of: &dyn Fn(usize) -> bool) -> String {
    let kept: Vec<&Line> = (p.lines.iter())
        .filter(|l| l.line > 0 && of(l.func) && l.own.iter().any(|v| *v > 0))
        .collect();
    let carried = used(p, kept.iter().map(|l| &l.own), usize::MAX);
    let sized = |m: &&usize| unit(p, **m) != Unit::Count;
    let first = carried.iter().find(sized).or(carried.first());
    let Some(&by) = carried.iter().find(|&&m| m == by).or(first) else {
        return String::new();
    };
    let mut kept: Vec<&Line> = kept.into_iter().filter(|l| l.own[by] > 0).collect();
    kept.sort_by_key(|l| (Reverse(l.own[by]), &p.funcs[l.func], l.line, &l.what));
    let others = used(p, kept.iter().map(|l| &l.own), by);
    let columns: Vec<usize> = std::iter::once(by).chain(others).collect();
    let mut head: Vec<String> = (columns.iter())
        .map(|&m| p.metrics[m].name.clone())
        .collect();
    head.push("line".into());
    let mut table = Table::new(head);
    for l in kept.iter().take(rows) {
        let mut row: Vec<String> = (columns.iter())
            .map(|&m| unit(p, m).text(l.own[m]))
            .collect();
        let f = &p.funcs[l.func];
        let file = f.file.as_deref().unwrap_or("?");
        row.push(format!("{file}:{}  {}  {}", l.line, f.name, l.text));
        table.rows.push(row);
    }
    let left = rest(kept.len().saturating_sub(rows), "lines");
    format!("\n{}{left}", table.text())
}

/// The call tree, each caller's heaviest callee first, without the paths under one percent.
fn tree(p: &Profile, by: usize, rows: usize) -> String {
    let (whole, totals) = (p.whole()[by], p.totals());
    let mut callees: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
    for (k, n) in p.nodes.iter().enumerate() {
        if totals[k][by] > 0 && totals[k][by] >= whole / 100 {
            callees.entry(n.caller).or_default().push(k);
        }
    }
    for list in callees.values_mut() {
        list.sort_by_key(|&k| Reverse(totals[k][by]));
    }
    let name = &p.metrics[by].name;
    let mut table = Table::new(vec![name.clone(), "".into(), "call tree".into()]);
    let mut todo: Vec<(usize, usize)> = Vec::new();
    let push = |todo: &mut Vec<_>, at: Option<usize>, depth: usize| {
        let list = callees.get(&at).into_iter().flatten().rev();
        todo.extend(list.map(|&k| (k, depth)));
    };
    push(&mut todo, None, 0);
    while let Some((k, depth)) = todo.pop() {
        if table.rows.len() > rows {
            todo.push((k, depth));
            break;
        }
        let v = totals[k][by];
        let name = &p.funcs[p.nodes[k].func].name;
        table.rows.push(vec![
            unit(p, by).text(v),
            share(v, whole),
            format!("{}{name}", "  ".repeat(depth)),
        ]);
        push(&mut todo, Some(k), depth + 1);
    }
    let shown = table.rows.len() - 1;
    let all: usize = callees.values().map(Vec::len).sum();
    table.text() + &rest(all - shown, "paths")
}

/// One function: its totals, who called it and what it called, each with what those calls did,
/// and its lines.
fn function(p: &Profile, f: usize, by: usize, rows: usize) -> String {
    let (whole, totals) = (p.whole(), p.totals());
    let (own, total) = &p.by_func()[f];
    let mut out = format!("{}{}\n", p.funcs[f].name, place(&p.funcs[f]));
    let mut table = Table::new(vec![
        "self".into(),
        "".into(),
        "with callees".into(),
        "".into(),
        "".into(),
    ]);
    for m in 0..p.metrics.len() {
        if total[m] > 0 {
            let text = |v| unit(p, m).text(v);
            table.rows.push(vec![
                text(own[m]),
                share(own[m], whole[m]),
                text(total[m]),
                share(total[m], whole[m]),
                p.metrics[m].name.clone(),
            ]);
        }
    }
    out += &table.text();
    let host = "(host)".to_string();
    let (mut callers, mut callees) = (BTreeMap::new(), BTreeMap::new());
    for (k, n) in p.nodes.iter().enumerate() {
        let caller = n.caller.map(|c| p.nodes[c].func);
        if n.func == f {
            let name = caller.map_or(&host, |c| &p.funcs[c].name);
            *callers.entry(name).or_default() += totals[k][by];
        }
        if caller == Some(f) {
            *callees.entry(&p.funcs[n.func].name).or_default() += totals[k][by];
        }
    }
    for (what, list) in [("callers", callers), ("callees", callees)] {
        let mut list: Vec<(&String, u64)> = list.into_iter().collect();
        if list.is_empty() {
            continue;
        }
        list.sort_by_key(|&(name, v)| (Reverse(v), name));
        let name = &p.metrics[by].name;
        let mut table = Table::new(vec![name.clone(), "".into(), what.into()]);
        for (name, v) in list.iter().take(rows) {
            let text = unit(p, by).text(*v);
            table
                .rows
                .push(vec![text, share(*v, total[by]), name.to_string()]);
        }
        out += &format!("\n{}", table.text());
        out += &rest(list.len().saturating_sub(rows), what);
    }
    out + &lines(p, by, rows, &|g| g == f)
}

/// The functions whose own `by` differs from the run `base`, the largest difference first.
/// Functions pair by name, so a line that moved changes nothing.
fn compare(p: &Profile, base: &Profile, by: usize, rows: usize) -> Result<String, String> {
    let name = &p.metrics[by].name;
    let from = (base.metric(name)).ok_or(format!("the baseline has no `{name}`"))?;
    let mut both: BTreeMap<&str, [u64; 2]> = BTreeMap::new();
    for (side, p, m) in [(0, base, from), (1, p, by)] {
        for (f, (own, _)) in p.funcs.iter().zip(p.by_func()) {
            both.entry(&f.name).or_default()[side] += own[m];
        }
    }
    let change = |[a, b]: [u64; 2]| {
        let sign = if b < a { '-' } else { '+' };
        let part = match a {
            0 => "new".to_string(),
            _ => format!("{sign}{}", share(a.abs_diff(b), a)),
        };
        [format!("{sign}{}", unit(p, by).text(a.abs_diff(b))), part]
    };
    let row = |v: [u64; 2], what: &str| {
        let mut row = v.map(|v| unit(p, by).text(v)).to_vec();
        row.extend(change(v));
        row.push(what.to_string());
        row
    };
    let head = ["baseline", "this run", "change", "", name];
    let mut table = Table::new(head.map(str::to_string).to_vec());
    (table.rows).push(row([base.whole()[from], p.whole()[by]], "the whole run"));
    let mut moved: Vec<_> = both.into_iter().filter(|(_, [a, b])| a != b).collect();
    moved.sort_by_key(|&(name, [a, b])| (Reverse(a.abs_diff(b)), name));
    for (name, v) in moved.iter().take(rows) {
        table.rows.push(row(*v, name));
    }
    let left = moved.len().saturating_sub(rows);
    Ok(table.text() + &rest(left, "functions that changed"))
}

/// What `vyrn profile` was asked, each a flag's value.
#[derive(Default)]
pub struct Ask<'a> {
    pub by: Option<&'a str>,
    pub function: Option<&'a str>,
    pub rows: Option<usize>,
    pub base: Option<Profile>,
}

/// Answers `ask` of `p`.
///
/// # Errors
///
/// A metric or a function the run does not have; the message lists or suggests the ones it has.
pub fn answer(p: &Profile, ask: &Ask) -> Result<String, String> {
    let rows = ask.rows.unwrap_or(ROWS);
    // Without a name, the report ranks by the first metric that `values` has.
    let ranked = |values: &Values| {
        let by = match ask.by {
            None => p.leading(values),
            Some(name) => p.metric(name),
        };
        by.ok_or_else(|| {
            let names: Vec<&str> = p.metrics.iter().map(|m| m.name.as_str()).collect();
            let asked = ask.by.unwrap_or_default();
            format!(
                "the run has no metric `{asked}` (it has {})",
                names.join(", ")
            )
        })
    };
    let mut whole = p.whole();
    if let Some(base) = &ask.base {
        for (v, m) in whole.iter_mut().zip(&p.metrics) {
            *v *= u64::from(base.metric(&m.name).is_some());
        }
        return compare(p, base, ranked(&whole)?, rows);
    }
    let Some(name) = ask.function else {
        return Ok(report(p, ranked(&whole)?, rows));
    };
    if let Some(f) = p.funcs.iter().position(|f| f.name == name) {
        return Ok(function(p, f, ranked(&p.by_func()[f].1)?, rows));
    }
    let near: Vec<&str> = (p.funcs.iter())
        .map(|f| f.name.as_str())
        .filter(|f| !f.is_empty() && f.to_lowercase().contains(&name.to_lowercase()))
        .take(rows)
        .collect();
    Err(match near.is_empty() {
        true => format!("no function `{name}` ran"),
        false => format!("no function `{name}` ran; these did: {}", near.join(", ")),
    })
}

/// A file another tool opens: its extension, the metric it holds and its writer.
type Export = (&'static str, &'static str, fn(&Profile, usize) -> String);

/// The formats VS Code and Chrome's DevTools open as a table and a flame graph. The first
/// labels its values as time and the second as bytes, so each holds that metric alone.
pub const EXPORTS: &[Export] = &[
    (".cpuprofile", "time", cpuprofile),
    (".heapprofile", "bytes", heapprofile),
];

/// `p` in the format `file`'s extension names.
///
/// # Errors
///
/// An unknown extension, or a run without the metric the format holds.
pub fn export(p: &Profile, file: &str) -> Result<String, String> {
    let Some((_, name, write)) = EXPORTS.iter().find(|e| file.ends_with(e.0)) else {
        let known: Vec<&str> = EXPORTS.iter().map(|e| e.0).collect();
        return Err(format!(
            "{file}: expected a name ending in {}",
            known.join(" or ")
        ));
    };
    let m = (p.metric(name)).ok_or(format!("the run has no `{name}`, which {file} holds"))?;
    Ok(write(p, m))
}

/// The `callFrame` of a function; lines and columns count from 0 there. The first of the
/// document's `locations` is the root's and function `f`'s is `f + 1`.
fn call_frame(p: &Profile, func: usize) -> String {
    let f = &p.funcs[func];
    let url = f.file.as_deref().map(crate::absolute).unwrap_or_default();
    format!(
        "{{\"functionName\":{},\"scriptId\":\"0\",\"url\":{},\"lineNumber\":{},\"columnNumber\":0}}",
        crate::json_str(&f.name),
        crate::json_str(&url),
        i64::from(f.line) - 1,
    )
}

/// VS Code's own field of both formats: where each `locationId` is in the workspace, lines and
/// columns from 1. Without it the viewer opens no file.
fn locations(p: &Profile) -> String {
    let mut rows = vec![format!("{{\"callFrame\":{ROOT_FRAME},\"locations\":[]}}")];
    for (k, f) in p.funcs.iter().enumerate() {
        let at = f.file.as_deref().map(crate::absolute).map(|file| {
            let name = crate::json_str(file.rsplit('/').next().unwrap_or(&file));
            let path = crate::json_str(&file);
            format!(
                "{{\"lineNumber\":{},\"columnNumber\":1,\"source\":{{\"name\":{name},\"path\":{path},\"sourceReference\":0}}}}",
                f.line
            )
        });
        let at = at.unwrap_or_default();
        rows.push(format!(
            "{{\"callFrame\":{},\"locations\":[{at}]}}",
            call_frame(p, k)
        ));
    }
    format!("\"$vscode\":{{\"locations\":[{}]}}", rows.join(",\n"))
}

/// The callees of each node, and of the host in the last place.
fn callees(p: &Profile) -> Vec<Vec<usize>> {
    let mut out = vec![Vec::new(); p.nodes.len() + 1];
    for (k, n) in p.nodes.iter().enumerate() {
        out[n.caller.unwrap_or(p.nodes.len())].push(k);
    }
    out
}

const ROOT_FRAME: &str = "{\"functionName\":\"(root)\",\"scriptId\":\"0\",\"url\":\"\",\"lineNumber\":-1,\"columnNumber\":-1}";

/// V8's CPU profile. Each path is one sample as long as its own time, callers before callees,
/// so the flame graph's time axis holds each path once and says nothing about when it ran.
fn cpuprofile(p: &Profile, m: usize) -> String {
    let callees = callees(p);
    let micros = |k: usize| p.nodes[k].own[m] / 1000;
    let ids = |list: &[usize]| {
        let ids: Vec<String> = list.iter().map(|k| (k + 2).to_string()).collect();
        ids.join(",")
    };
    let mut nodes = vec![format!(
        "{{\"id\":1,\"locationId\":0,\"callFrame\":{ROOT_FRAME},\"hitCount\":0,\"children\":[{}]}}",
        ids(&callees[p.nodes.len()])
    )];
    for (k, n) in p.nodes.iter().enumerate() {
        nodes.push(format!(
            "{{\"id\":{},\"locationId\":{},\"callFrame\":{},\"hitCount\":1,\"children\":[{}]}}",
            k + 2,
            n.func + 1,
            call_frame(p, n.func),
            ids(&callees[k]),
        ));
    }
    // Depth first, so a caller's callees lie next to each other on the axis.
    let mut order = Vec::new();
    let mut todo: Vec<usize> = callees[p.nodes.len()].iter().rev().copied().collect();
    while let Some(k) = todo.pop() {
        order.push(k);
        todo.extend(callees[k].iter().rev());
    }
    // A sample lasts until the next one's delta.
    let lasts = order.iter().map(|&k| micros(k));
    let deltas: Vec<String> = std::iter::once(0)
        .chain(lasts.take(order.len().saturating_sub(1)))
        .map(|v| v.to_string())
        .collect();
    let end: u64 = order.iter().map(|&k| micros(k)).sum();
    format!(
        "{{\"nodes\":[{}],\"startTime\":0,\"endTime\":{end},\"samples\":[{}],\"timeDeltas\":[{}],{}}}\n",
        nodes.join(",\n"),
        ids(&order),
        deltas.join(","),
        locations(p),
    )
}

/// V8's sampling heap profile: a tree of call frames, each with the bytes it made itself.
fn heapprofile(p: &Profile, m: usize) -> String {
    let callees = callees(p);
    // A caller comes before its callees, so from the end each callee's text is ready.
    let mut texts: Vec<String> = vec![String::new(); p.nodes.len()];
    let children = |k: usize, texts: &mut Vec<String>| {
        let list = callees[k].iter().map(|&c| std::mem::take(&mut texts[c]));
        list.collect::<Vec<_>>().join(",\n")
    };
    for k in (0..p.nodes.len()).rev() {
        texts[k] = format!(
            "{{\"locationId\":{},\"callFrame\":{},\"selfSize\":{},\"id\":{},\"children\":[{}]}}",
            p.nodes[k].func + 1,
            call_frame(p, p.nodes[k].func),
            p.nodes[k].own[m],
            k + 2,
            children(k, &mut texts),
        );
    }
    let top = children(p.nodes.len(), &mut texts);
    format!(
        "{{\"head\":{{\"locationId\":0,\"callFrame\":{ROOT_FRAME},\"selfSize\":0,\"id\":1,\"children\":[{top}]}},\"samples\":[],{}}}\n",
        locations(p),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vyrn_lower::profile::Node;

    fn one(own: u64) -> Profile {
        let mut p = Profile::new(&["time"]);
        let func = |name: &str| Func {
            name: name.to_string(),
            file: None,
            line: 1,
        };
        p.func(func("main"));
        p.func(func("work"));
        let node = |func, caller, v: u64| Node {
            func,
            caller,
            own: vec![v * 1000],
        };
        p.nodes = vec![node(0, None, own), node(1, Some(0), 3)];
        p
    }

    #[test]
    fn a_sample_lasts_until_the_next_delta() {
        let text = export(&one(5), "a.cpuprofile").unwrap();
        assert!(
            text.contains("\"endTime\":8,\"samples\":[2,3],\"timeDeltas\":[0,5]"),
            "{text}"
        );
    }

    #[test]
    fn an_export_refuses_a_run_without_its_metric() {
        assert!(export(&one(5), "a.heapprofile")
            .unwrap_err()
            .contains("no `bytes`"));
        assert!(export(&one(5), "a.svg")
            .unwrap_err()
            .contains(".cpuprofile"));
    }

    #[test]
    fn an_empty_run_reports_and_exports() {
        let p = Profile::new(&["time", "bytes"]);
        assert!(report(&p, 0, ROWS).starts_with("run: "));
        for e in EXPORTS {
            export(&p, e.0).unwrap();
        }
    }

    #[test]
    fn a_comparison_leaves_out_what_did_not_change() {
        let ask = Ask {
            base: Some(one(4)),
            ..Default::default()
        };
        let text = answer(&one(5), &ask).unwrap();
        assert!(text.contains("+25.0%  main"), "{text}");
        assert!(!text.contains("work"), "{text}");
    }
}
