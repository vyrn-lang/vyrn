//! What each line costs as glyphs: the marks an editor draws in the code for a copy, an
//! allocation, a check that is kept or proved, and the hover of each. `vyrn-lsp` draws them as
//! inlay hints and the playground in its own editor, from the one table [`GLYPHS`].
//!
//! Every position is a 1-based line and column in characters, as in [`Span`].

use crate::core::Span;
use crate::{Analysis, CostItem, CostLine};

/// The verb of a check row `why --cost` keeps. A run counts no blocks for it.
pub const KEPT: &str = "check kept";

/// The verbs of the proof glyph: a check the compiler proved and a call the emitter erases.
/// Its hover's proof is resolved on demand ([`resolve`]).
pub const PROOFS: [&str; 2] = ["check proved", "call erased"];

/// The hover title of a proved check, which [`heading`] words with its count.
const PROOFS_TITLE: &str = "check proved";

/// The glyph of [`PROOFS`].
const PROVED: &str = "\u{21d2}";

/// Each verb's compact glyph and hover title, keyed by [`CostLine::verb`]: the one table of
/// the editor's cost glyphs.
pub const GLYPHS: [(&str, &str, &str); 11] = [
    ("copies", "\u{29c9}", "copies"),
    ("allocates", "\u{229e}", "allocates"),
    ("enters", "\u{2198}", "enters an allocating function"),
    ("grows", "\u{2197}", "may grow"),
    (KEPT, "?", "check kept"),
    ("check refused", "\u{2717}", "check refused"),
    ("call kept", "\u{21ba}", "call kept"),
    (PROOFS[0], PROVED, PROOFS_TITLE),
    (PROOFS[1], PROVED, "call erased"),
    ("backtracks", "\u{21bb}", "backtracks"),
    ("clause unstated", "\u{2205}", "clause not stated"),
];

/// `n` in superscript digits; empty for 1, as a noun of one fact has no `x1`.
fn superscript(n: usize) -> String {
    const DIGITS: [char; 10] = [
        '\u{2070}', '\u{b9}', '\u{b2}', '\u{b3}', '\u{2074}', '\u{2075}', '\u{2076}', '\u{2077}',
        '\u{2078}', '\u{2079}',
    ];
    match n {
        1 => String::new(),
        n => (n.to_string().bytes())
            .map(|d| DIGITS[usize::from(d - b'0')])
            .collect(),
    }
}

/// One cost row of the document in the compact style: a verb's glyph on a line, or the blocks
/// the last run made there. [`groups`], the expression hover and `vyrn/costRows` read it.
pub struct Row {
    /// 1-based line.
    pub line: usize,
    /// The glyph with its count in superscript.
    pub glyph: String,
    pub count: usize,
    /// Where each fact of the row stands; empty for the last run's blocks.
    pub spans: Vec<Span>,
    /// A bold title with the glyph and count, a line per noun with its count and reason, the
    /// loops around it and a fix where one is plain. A client adds its own link to the report.
    pub hover: String,
    /// Whether the row is a proof glyph, whose proofs [`resolve`] adds.
    pub proof: bool,
    /// The bare glyph and the title words; for a verb [`GLYPHS`] lacks and for the last run's
    /// blocks, the row's label and no title.
    mark: String,
    title: &'static str,
    /// Each noun with the range of each of its sites, `None` where no expression spells one;
    /// empty for a row [`GLYPHS`] lacks.
    items: Vec<(CostItem, Vec<Option<Span>>)>,
    depth: u32,
    fix: Option<&'static str>,
}

impl Row {
    /// A row with no facts of its own, whose glyph is `mark`: it stands at the line's end.
    pub fn plain(line: usize, mark: String, count: usize, hover: String) -> Row {
        Row {
            line,
            glyph: mark.clone(),
            count,
            spans: Vec::new(),
            hover,
            proof: false,
            mark,
            title: "",
            items: Vec::new(),
            depth: 0,
            fix: None,
        }
    }
}

/// Whether a source expression spells `span`.
fn spelled(span: &Span) -> bool {
    span.start.1 > 0 && span.end.1 > 0
}

/// The place just past the last character of 1-based `line` of `src`.
fn line_end(src: &str, line: usize) -> (usize, usize) {
    let text = src.lines().nth(line - 1).unwrap_or("");
    (line, text.chars().count() + 1)
}

/// The rows of a document that no profile adds to: by function, then by line.
pub fn rows(analysis: &Analysis) -> Vec<Row> {
    (analysis.cost.iter())
        .flat_map(|f| f.lines.iter().map(compact))
        .collect()
}

/// `hover` of a proof glyph on `line` with the line's proofs before it: each removed check's
/// goal and premises, as `vyrn why --proofs` prints them, and their count, the conjuncts, in
/// its title. `proofs` is the traced analysis's ([`Analysis::proofs`]).
pub fn proved(hover: &str, line: usize, proofs: &[(usize, String)]) -> String {
    let text: Vec<&str> = (proofs.iter())
        .filter(|(l, _)| *l == line)
        .map(|(_, t)| t.as_str())
        .collect();
    let proof = match text.is_empty() {
        true => "No check on this line rests on a proof the traced walk found.".to_string(),
        false => format!("```\n{}\n```", text.join("\n")),
    };
    let conjuncts = match text.len() {
        0 => " proved**".to_string(),
        1 => " proved, 1 conjunct**".to_string(),
        n => format!(" proved, {n} conjuncts**"),
    };
    format!("{proof}\n\n{}", hover.replacen(" proved**", &conjuncts, 1))
}

/// One line of a hover: the count of the item's sites it covers, when more than one, then the
/// item in words.
fn item_line(item: &CostItem, n: usize) -> String {
    match n {
        1 => format!("\n- {}", item.text(1)),
        n => format!("\n- {n}\u{d7} {}", item.text(1)),
    }
}

/// A hover's bold title: the glyph, its words and the count of its facts. A proved check
/// counts its checks before the words, and [`resolve`] adds the conjuncts they prove: one
/// index check proves two.
fn heading(mark: &str, title: &str, count: usize) -> String {
    match (title, count) {
        (PROOFS_TITLE, 1) => format!("**{mark} 1 check proved**"),
        (PROOFS_TITLE, n) => format!("**{mark} {n} checks proved**"),
        _ => format!("**{mark} {title} {count}**"),
    }
}

/// The note on the loops around a fact and the fixes that close a hover.
fn tail(depth: u32, fixes: &[&str]) -> String {
    let mut out = match depth {
        0 => String::new(),
        1 => "\n\nIn a loop.".to_string(),
        d => format!("\n\nIn {d} nested loops."),
    };
    for fix in fixes {
        out += &format!("\n\nFix: {fix}");
    }
    out
}

/// One row as a compact glyph: its glyph and count, and a hover with a bold title, a line per
/// noun with its count and reason, the loops around it and a fix where one is plain. A verb
/// [`GLYPHS`] lacks shows its words.
pub fn compact(row: &CostLine) -> Row {
    let items: Vec<(CostItem, Vec<Option<Span>>)> = (row.items.iter())
        .map(|i| {
            (
                i.clone(),
                i.spans.iter().map(|s| spelled(s).then_some(*s)).collect(),
            )
        })
        .collect();
    let spans: Vec<Span> = (items.iter())
        .flat_map(|(_, r)| r.iter().flatten().copied())
        .collect();
    let proof = PROOFS.contains(&row.verb);
    let Some(&(_, glyph, title)) = GLYPHS.iter().find(|g| g.0 == row.verb) else {
        let mut plain = Row::plain(row.line, row.label.clone(), row.count, row.text.clone());
        (plain.spans, plain.proof) = (spans, proof);
        return plain;
    };
    let fix =
        (row.verb == "grows" && row.depth > 0).then_some("`reserve` the capacity before the loop.");
    let lines: String = (items.iter()).map(|(i, r)| item_line(i, r.len())).collect();
    let hover = format!(
        "{}\n{lines}{}",
        heading(glyph, title, row.count),
        tail(row.depth, fix.as_slice())
    );
    Row {
        line: row.line,
        glyph: format!("{glyph}{}", superscript(row.count)),
        count: row.count,
        spans,
        hover,
        proof,
        mark: glyph.to_string(),
        title,
        items,
        depth: row.depth,
        fix,
    }
}

/// The facts of one line whose expressions end at one position, drawn as one hint there, or at
/// the line's end for facts no expression spells.
pub struct Group {
    pub at: (usize, usize),
    /// Each verb's glyph with the count of its facts here in superscript.
    pub label: String,
    /// Per verb a bold title with its count and a line per noun, then the loops around them
    /// and the fixes once. A client adds its own link to the report.
    pub hover: String,
    pub proof: bool,
}

/// The groups of `rows`, line by line: one after each expression a fact is about, where the
/// facts whose expressions end there share it, and one at the line's end for facts no
/// expression spells and rows with no facts.
pub fn groups(rows: &[Row], src: &str) -> Vec<Group> {
    let mut out = Vec::new();
    for line in rows.chunk_by(|a, b| a.line == b.line) {
        let mut ends: Vec<(usize, usize)> = line
            .iter()
            .flat_map(|r| r.spans.iter().map(|s| s.end))
            .collect();
        ends.sort_unstable();
        ends.dedup();
        let places = ends.into_iter().map(Some).chain([None]);
        for place in places {
            let here = |r: &Option<Span>| r.map(|r| r.end) == place;
            let (mut label, mut parts, mut proof) = (String::new(), Vec::new(), false);
            let (mut depth, mut fixes) = (0, Vec::new());
            for row in line {
                if row.items.is_empty() {
                    if place.is_none() {
                        label += &row.mark;
                        parts.push(row.hover.clone());
                        proof |= row.proof;
                    }
                    continue;
                }
                let mut count = 0;
                let mut lines = String::new();
                for (item, ranges) in &row.items {
                    let n = ranges.iter().filter(|r| here(r)).count();
                    if n > 0 {
                        count += n;
                        lines += &item_line(item, n);
                    }
                }
                if count == 0 {
                    continue;
                }
                label += &format!("{}{}", row.mark, superscript(count));
                parts.push(format!("{}\n{lines}", heading(&row.mark, row.title, count)));
                proof |= row.proof;
                depth = depth.max(row.depth);
                fixes.extend(row.fix.filter(|f| !fixes.contains(f)));
            }
            if parts.is_empty() {
                continue;
            }
            out.push(Group {
                at: place.unwrap_or_else(|| line_end(src, line[0].line)),
                label,
                hover: format!("{}{}", parts.join("\n\n"), tail(depth, &fixes)),
                proof,
            });
        }
    }
    out
}
