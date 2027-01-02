//! What each line of the open document costs, as inlay hints, and what the last profile counted,
//! as code lenses.
//!
//! The rows are `vyrn why --cost`'s, read from [`Analysis::cost`]. In the full style the words
//! are its words: the label is the row's few plain words, the tooltip its full text in Markdown.
//! When the document's last `vyrn run --profile` matches its source ([`vyrn_lower::profile`]),
//! each allocating row also shows the blocks that run made there, and each function the blocks
//! it made. In the compact style ([`crate::compact_hints`]) a row is one glyph of
//! [`vyrn_frontend::glyphs::GLYPHS`] with its count, and its hover says the result, what it
//! rests on, and links to the full text.

use lsp_types::{
    InlayHint, InlayHintLabel, InlayHintTooltip, MarkupContent, MarkupKind, Position, Range, Url,
};
use std::collections::BTreeMap;
use vyrn_frontend::core::Span;
use vyrn_frontend::glyphs::{compact, groups, Group, More, Row, PROOFS};
use vyrn_frontend::symbols::FnNote;
use vyrn_frontend::{Analysis, CheckProof, CostLine, FnCost, SymbolKind};
use vyrn_lower::profile::{self, Found, Profile, Sites};

use crate::{char_col_to_utf16, line_of_text, uri_path, Lines, Text};

/// The last run of the document at `path`, if its stamp is the buffer's `src` and the modules
/// `analysis` linked.
fn last_run(path: Option<&str>, src: &str, analysis: &Analysis) -> Found {
    match path {
        Some(p) => profile::load(p, &profile::stamp(src, &analysis.module_hashes)),
        None => Found::Never,
    }
}

/// The blocks a run counted; `None` for a run that only sampled.
fn counted(run: &Profile) -> Option<Sites> {
    run.metric("blocks").map(|_| run.sites())
}

/// The last run's blocks per site, when the run is fresh and counted them.
fn last_sites(path: Option<&str>, src: &str, analysis: &Analysis) -> Option<Sites> {
    match last_run(path, src, analysis) {
        Found::Fresh(run) => counted(&run),
        Found::Stale | Found::Never => None,
    }
}

/// `[blocks, bytes]` the run made at `row` of `f`.
fn ran(run: &Sites, f: &FnCost, row: &CostLine) -> [u64; 2] {
    let at = (f.name.clone(), row.line as u32, row.verb.to_string());
    run.get(&at).map_or([0, 0], |c| [c[0], c[1]])
}

/// One row as an end-of-line label: its few plain words, and after a middle dot the blocks of
/// the last run.
fn label(f: &FnCost, row: &CostLine, run: Option<&Sites>) -> String {
    match run {
        Some(run) if row.blocks => {
            format!("{} \u{b7} {} blocks", row.label, ran(run, f, row)[0])
        }
        _ => row.label.clone(),
    }
}

/// One row as tooltip Markdown: `why --cost`'s text, the loops it sits in and the run's counts.
fn tooltip(f: &FnCost, row: &CostLine, run: Option<&Sites>) -> String {
    let mut out = row.text.clone();
    match row.depth {
        0 => {}
        1 => out += " (in a loop)",
        d => out += &format!(" (in {d} nested loops)"),
    }
    match run {
        Some(run) if row.blocks => {
            let [blocks, bytes] = ran(run, f, row);
            out + &format!("\n\nLast run: {blocks} blocks, {bytes} bytes.")
        }
        _ => out,
    }
}

/// The glyph of the blocks the last run made on a line.
const LAST_RUN: &str = "\u{d7}";

fn markdown(value: String) -> MarkupContent {
    MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    }
}

/// The link that ends a compact hover on 1-based `line` of `uri`. The extension's `vyrn.whyCost`
/// command runs the report on the active file, and `vyrn._showWhy` opens the answer of
/// `vyrn/whyLine` beside it.
pub fn link(more: More, uri: &str, line: usize) -> String {
    let command = match more {
        More::Costs => "vyrn.whyCost".to_string(),
        More::Proof | More::Reason => {
            let args = serde_json::json!([uri, line]).to_string();
            let args: String = (args.bytes())
                .map(|b| match b {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' | b'/' => {
                        char::from(b).to_string()
                    }
                    b => format!("%{b:02X}"),
                })
                .collect();
            format!("vyrn._showWhy?{args}")
        }
    };
    format!("[{}](command:{command})", more.title())
}

/// The groups of `rows` of the document `uri`, each hover ending with its [`link`] and each
/// line number in it a link to the line. `proofs` as [`groups`] takes it.
pub fn linked(rows: &[Row], uri: &str, src: &str, proofs: &[CheckProof]) -> Vec<Group> {
    let mut out = groups(rows, src, proofs, &|n| format!("[line {n}]({uri}#L{n})"));
    for g in &mut out {
        g.hover += &format!("\n\n{}", link(g.more, uri, g.at.0));
    }
    out
}

/// The place `at`, a 1-based line and column, in the terms of LSP.
pub fn position(src: &(impl Text + ?Sized), (line, col): (usize, usize)) -> Position {
    Position {
        line: (line - 1) as u32,
        character: char_col_to_utf16(line_of_text(src, line - 1), col - 1),
    }
}

/// `span` as an LSP range of `src`.
pub fn range(src: &(impl Text + ?Sized), span: &Span) -> Range {
    Range {
        start: position(src, span.start),
        end: position(src, span.end),
    }
}

/// The compact rows of one line's rows of `f`: one per row, then, after a fresh run, the
/// blocks it made on the line.
fn compact_rows(f: &FnCost, rows: &[&CostLine], run: Option<&Sites>) -> Vec<Row> {
    let mut out: Vec<Row> = rows.iter().map(|r| compact(r)).collect();
    // A check or a kept call makes no block, so a run counts none for it.
    let blocking: Vec<&&CostLine> = rows.iter().filter(|r| r.blocks).collect();
    if let Some(run) = run.filter(|_| !blocking.is_empty()) {
        let [blocks, bytes] = (blocking.iter())
            .map(|r| ran(run, f, r))
            .fold([0, 0], |a, b| [a[0] + b[0], a[1] + b[1]]);
        out.push(Row::plain(
            rows[0].line,
            format!("{LAST_RUN}{blocks}"),
            blocks as usize,
            format!(
                "**{LAST_RUN} Allocated {blocks} times in the last run**\n\n{bytes} bytes, measured \
                 by `vyrn run --profile`"
            ),
        ));
    }
    out
}

/// The compact rows of lines `from..=to` (1-based) of the document at `path`, whose buffer is
/// `src`: by function, then by line.
pub fn rows(
    analysis: &Analysis,
    path: Option<&str>,
    src: &str,
    from: usize,
    to: usize,
) -> Vec<Row> {
    let mut out = Vec::new();
    let mut run = None;
    for f in &analysis.cost {
        let rows: Vec<&CostLine> = (f.lines.iter())
            .filter(|r| (from..=to).contains(&r.line))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let fresh = (run.get_or_insert_with(|| last_sites(path, src, analysis))).as_ref();
        for line_rows in rows.chunk_by(|a, b| a.line == b.line) {
            out.extend(compact_rows(f, line_rows, fresh));
        }
    }
    out
}

/// The position just past the last character of 1-based `line` of `src`.
fn line_end(src: &(impl Text + ?Sized), line: usize) -> Position {
    let text = line_of_text(src, line - 1);
    Position {
        line: (line - 1) as u32,
        character: char_col_to_utf16(text, text.chars().count()),
    }
}

/// The hints for lines `from..=to` (1-based) that allocate, copy, grow a container, enter an
/// allocating function, keep a check, prove one or erase a call; a line with none of them has
/// no hint. In the compact style a hint stands after each [`Group`], the outermost expression
/// that holds its facts, with the group's glyphs and hover ([`linked`]): an editor hovers
/// a hint as its own element. A hint with a proof glyph carries the document's `uri` and the
/// place of its group as `data`, for [`resolve`]. The full style shows only costs, in words, at the end of
/// each line.
pub fn hints(
    analysis: &Analysis,
    uri: &str,
    path: Option<&str>,
    src: &str,
    from: usize,
    to: usize,
) -> Vec<InlayHint> {
    let hint = |position: Position, label: String, tip: String, data| InlayHint {
        position,
        label: InlayHintLabel::String(label),
        kind: None,
        text_edits: None,
        tooltip: Some(InlayHintTooltip::MarkupContent(markdown(tip))),
        padding_left: Some(true),
        padding_right: None,
        data,
    };
    let lines = Lines::of(src);
    if crate::compact_hints() {
        let rows = rows(analysis, path, src, from, to);
        return (linked(&rows, uri, src, &[]).into_iter())
            .map(|g| {
                let data =
                    (g.more == More::Proof).then(|| serde_json::json!({ "uri": uri, "at": g.at }));
                hint(position(&lines, g.at), g.label, g.hover, data)
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut run = None;
    for f in &analysis.cost {
        let rows: Vec<&CostLine> = (f.lines.iter())
            .filter(|r| (from..=to).contains(&r.line) && !PROOFS.contains(&r.verb))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let fresh = (run.get_or_insert_with(|| last_sites(path, src, analysis))).as_ref();
        for line_rows in rows.chunk_by(|a, b| a.line == b.line) {
            let labels: Vec<String> = line_rows.iter().map(|r| label(f, r, fresh)).collect();
            let tips: Vec<String> = line_rows.iter().map(|r| tooltip(f, r, fresh)).collect();
            let at = line_rows[0].line;
            out.push(hint(
                line_end(&lines, at),
                labels.join(", "),
                tips.join("\n\n"),
                None,
            ));
        }
    }
    out
}

/// The proof glyph's hint `hint`, which stands at `at`, with the facts its proofs rest on in its
/// hover. The server runs the traced `analysis` only for this request.
pub fn resolve(
    mut hint: InlayHint,
    at: (usize, usize),
    analysis: &Analysis,
    uri: &Url,
    src: &str,
) -> InlayHint {
    let rows = rows(analysis, uri_path(uri).as_deref(), src, at.0, at.0);
    let groups = linked(&rows, uri.as_str(), src, &analysis.proofs);
    if let Some(g) = groups.into_iter().find(|g| g.at == at) {
        hint.tooltip = Some(InlayHintTooltip::MarkupContent(markdown(g.hover)));
    }
    hint
}

/// The lenses of the last profile, then one per inferred contract. A fresh profile puts `last run: N blocks` above each function
/// with a row that makes blocks; a stale one puts one lens saying so above the first function with a
/// row. With no profile, no lens: the line hints say what each line costs. Each lens is
/// `{ line, title }`, `line` 0-based.
pub fn lenses(analysis: &Analysis, path: Option<&str>, src: &str) -> Vec<serde_json::Value> {
    let mut out = run_lenses(analysis, path, src);
    out.extend(contract_lenses(analysis));
    out
}

/// One lens above each function of the document that `notes` names: the title, the rest as its
/// `tooltip`, and the `col` of the name, whose references a click lists. The notes may be of an
/// earlier text of it, so the line is the one the function has now.
pub fn note_lenses(analysis: &Analysis, notes: &[FnNote]) -> Vec<serde_json::Value> {
    (notes.iter())
        .filter_map(|n| {
            let (ty, member) = match n.name.split_once('.') {
                Some((ty, member)) => (Some(ty), member),
                None => (None, n.name.as_str()),
            };
            let line = match ty {
                Some(_) => n.line,
                None => (analysis.symbols.iter())
                    .find(|s| {
                        s.file.is_none() && s.name == member && s.kind == SymbolKind::Function
                    })
                    .map(|s| s.line)?,
            };
            let col = (analysis.symbols.iter())
                .find(|s| s.file.is_none() && s.line == line)
                .map_or(0, |s| s.col.saturating_sub(1));
            let line = line.saturating_sub(1);
            Some(
                serde_json::json!({ "line": line, "title": n.title, "tooltip": n.why, "col": col }),
            )
        })
        .collect()
}

/// One lens per inferred contract a whole-body proof reads, above its function or type:
/// the facts its signature does not state, and whether they are proved.
fn contract_lenses(analysis: &Analysis) -> Vec<serde_json::Value> {
    (analysis.contracts.iter())
        .filter_map(|c| {
            let line = c.line.or_else(|| {
                (analysis.symbols.iter())
                    .find(|s| s.file.is_none() && s.name == c.name && s.kind == SymbolKind::Type)
                    .map(|s| s.line)
            })?;
            Some(serde_json::json!({ "line": line.saturating_sub(1), "title": c.text }))
        })
        .collect()
}

/// One lens above each function of the document that `run` ran or counted: its share of the
/// run's leading metric, with its callees and alone, and the blocks its lines made.
fn ran_lenses(analysis: &Analysis, run: &Profile) -> Vec<serde_json::Value> {
    let mut said: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    if let Some(by) = run.leading(&run.whole()) {
        let (whole, name) = (run.whole()[by], &run.metrics[by].name);
        for (f, (own, total)) in run.funcs.iter().zip(run.by_func()) {
            if f.file.as_ref() == Some(&run.root) && total[by] > 0 {
                let [total, own] = [total[by], own[by]].map(|v| profile::share(v, whole));
                let text = format!("{total} of {name}, {own} its own");
                said.entry(f.line as usize).or_default().push(text);
            }
        }
    }
    if let Some(sites) = counted(run) {
        for f in &analysis.cost {
            let makes = |r: &&CostLine| r.blocks;
            let rows: Vec<&CostLine> = f.lines.iter().filter(makes).collect();
            if !rows.is_empty() {
                let blocks: u64 = rows.iter().map(|r| ran(&sites, f, r)[0]).sum();
                let text = format!("{blocks} blocks");
                said.entry(f.line).or_default().push(text);
            }
        }
    }
    let lens = |(line, said): (usize, Vec<String>)| {
        let title = format!("last run: {}", said.join(" \u{b7} "));
        serde_json::json!({ "line": line.saturating_sub(1), "title": title })
    };
    said.into_iter().map(lens).collect()
}

/// The lenses of the last profile ([`lenses`]).
fn run_lenses(analysis: &Analysis, path: Option<&str>, src: &str) -> Vec<serde_json::Value> {
    let lens = |f: &FnCost, title: String| serde_json::json!({ "line": f.line.saturating_sub(1), "title": title });
    match last_run(path, src, analysis) {
        Found::Fresh(run) => ran_lenses(analysis, &run),
        Found::Stale => (analysis.cost.first())
            .map(|f| {
                lens(
                    f,
                    "profile stale: the source changed since the last `vyrn run --profile`".into(),
                )
            })
            .into_iter()
            .collect(),
        Found::Never => Vec::new(),
    }
}
