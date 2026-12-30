//! What each line costs as glyphs: the marks an editor draws in the code for a copy, an
//! allocation, a check that is kept or proved, and the hover of each. `vyrn-lsp` draws them as
//! inlay hints and the playground in its own editor, from the one table [`GLYPHS`].
//!
//! Every position is a 1-based line and column in characters, as in [`Span`].

use crate::core::Span;
use crate::{Analysis, CheckProof, CostItem, CostLine};

/// The verb of a check row `why --cost` keeps. A run counts no blocks for it.
pub const KEPT: &str = "check kept";

/// The verbs of the proof glyph: a check the compiler proved and a call the emitter erases.
pub const PROOFS: [&str; 2] = ["check proved", "call erased"];

/// What the link that ends a hover opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum More {
    /// Every step of the proofs on the line.
    Proof,
    /// The whole reason of what the line keeps.
    Reason,
    /// Every cost of the file, as `vyrn why --cost` prints it.
    Costs,
}

impl More {
    /// The words of the link.
    pub fn title(self) -> &'static str {
        match self {
            More::Proof => "Show full proof",
            More::Reason => "Show full reason",
            More::Costs => "Show all costs",
        }
    }
}

/// How a client shows one verb.
pub struct Glyph {
    /// [`CostLine::verb`].
    verb: &'static str,
    glyph: &'static str,
    /// The hover's first line: what this means for the reader.
    title: &'static str,
    more: More,
}

const fn glyph(verb: &'static str, glyph: &'static str, title: &'static str, more: More) -> Glyph {
    Glyph {
        verb,
        glyph,
        title,
        more,
    }
}

/// The one table of the editor's cost glyphs.
pub const GLYPHS: [Glyph; 11] = [
    glyph("copies", "\u{29c9}", "Makes a copy", More::Costs),
    glyph("allocates", "\u{229e}", "Allocates memory", More::Costs),
    glyph(
        "enters",
        "\u{2198}",
        "Calls a function that allocates",
        More::Costs,
    ),
    glyph(
        "grows",
        "\u{2197}",
        "Allocates when it runs out of room",
        More::Costs,
    ),
    glyph(KEPT, "?", "Checked when this runs", More::Reason),
    glyph(
        "check refused",
        "\u{2717}",
        "Refused, this module must be proved",
        More::Reason,
    ),
    glyph(
        "call kept",
        "\u{21ba}",
        "Runs, though nothing reads its result",
        More::Reason,
    ),
    glyph(
        PROOFS[0],
        "\u{21d2}",
        "Always safe, no check needed",
        More::Proof,
    ),
    glyph(
        PROOFS[1],
        "\u{21d2}",
        "Left out, it changes nothing",
        More::Costs,
    ),
    glyph("backtracks", "\u{21bb}", "Can be slow", More::Costs),
    glyph(
        "clause unstated",
        "\u{2205}",
        "Promises nothing for these types",
        More::Reason,
    ),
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
/// the last run made there. [`groups`] and `vyrn/costRows` read it.
pub struct Row {
    /// 1-based line.
    pub line: usize,
    /// The glyph with its count in superscript.
    pub glyph: String,
    pub count: usize,
    /// Where each fact of the row stands; empty for the last run's blocks.
    pub spans: Vec<Span>,
    /// What the glyph says of all its facts, without the proofs ([`groups`]) and the link.
    pub hover: String,
    pub more: More,
    /// The entry of [`GLYPHS`] with the row's facts and its loops; `None` for a verb that has no
    /// entry and for the last run's blocks.
    of: Option<(&'static Glyph, Vec<CostItem>, u32)>,
}

impl Row {
    /// A row with no facts of its own, whose glyph is `mark`: it stands at the line's end.
    pub fn plain(line: usize, mark: String, count: usize, hover: String) -> Row {
        Row {
            line,
            glyph: mark,
            count,
            spans: Vec::new(),
            hover,
            more: More::Costs,
            of: None,
        }
    }
}

/// Whether a source expression spells `span`.
fn spelled(span: &Span) -> bool {
    span.start.1 > 0 && span.end.1 > 0
}

/// Where the glyph of a fact at `span` stands: past its expression, or `None`, the line's end.
fn place(span: &Span) -> Option<(usize, usize)> {
    spelled(span).then_some(span.end)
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

/// `parts` as a sentence lists them: `a, b and c`.
fn list(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// The facts `proofs` rest on, each once, one line per place that makes them true: the facts,
/// then the place, whose line number `link` turns into Markdown.
fn grounds(proofs: &[&CheckProof], link: &dyn Fn(usize) -> String) -> String {
    let mut by: Vec<(&str, Option<usize>, Vec<String>)> = Vec::new();
    for g in proofs.iter().flat_map(|p| &p.grounds) {
        let fact = format!("`{}`", g.fact);
        match (by.iter_mut()).find(|b| (b.0, b.1) == (&g.words, g.line)) {
            Some(b) if b.2.contains(&fact) => {}
            Some(b) => b.2.push(fact),
            None => by.push((&g.words, g.line, vec![fact])),
        }
    }
    let mut out = String::new();
    if proofs.iter().any(|p| !p.reached) {
        out += "\n\nNo run reaches this code";
    }
    for (words, line, facts) in by {
        let place: Vec<String> = (!words.is_empty())
            .then(|| words.to_string())
            .into_iter()
            .chain(line.map(link))
            .collect();
        out += "\n\n";
        match facts[0] == "``" {
            true => out += &place.join(" "),
            false => out += &format!("{}: {}", list(&facts), place.join(" ")),
        }
    }
    out
}

/// What a glyph says of `items`, each with the count of its sites, `depth` loops deep:
/// `title` in bold, then a paragraph per item and per fix.
fn say(g: &Glyph, title: &str, items: &[(&CostItem, usize)], depth: u32) -> String {
    // A proved check costs nothing, so a loop changes nothing.
    let loops = match depth {
        _ if PROOFS.contains(&g.verb) => String::new(),
        0 => String::new(),
        1 => ", in a loop".to_string(),
        d => format!(", in {d} nested loops"),
    };
    let mut out = format!("**{} {title}{loops}**", g.glyph);
    for (item, n) in items.iter().filter(|(i, _)| !i.brief.is_empty()) {
        out += "\n\n";
        if *n > 1 {
            out += &format!("{n}\u{d7} ");
        }
        out += &item.brief;
    }
    let mut fixes: Vec<&str> = (items.iter())
        .filter_map(|(i, _)| i.fix.as_deref())
        .collect();
    fixes.dedup();
    for fix in fixes {
        out += &format!("\n\nFix: {fix}");
    }
    out
}

/// One row as a compact glyph. A verb [`GLYPHS`] lacks shows its words.
pub fn compact(row: &CostLine) -> Row {
    let spans = (row.items.iter()).flat_map(|i| i.spans.iter().copied().filter(spelled));
    let spans: Vec<Span> = spans.collect();
    let Some(g) = GLYPHS.iter().find(|g| g.verb == row.verb) else {
        let mut plain = Row::plain(row.line, row.label.clone(), row.count, row.text.clone());
        plain.spans = spans;
        return plain;
    };
    let items: Vec<(&CostItem, usize)> = (row.items.iter()).map(|i| (i, i.spans.len())).collect();
    Row {
        line: row.line,
        glyph: format!("{}{}", g.glyph, superscript(row.count)),
        count: row.count,
        spans,
        hover: say(g, g.title, &items, row.depth),
        more: g.more,
        of: Some((g, row.items.clone(), row.depth)),
    }
}

/// The facts of one line whose expressions end at one position, drawn as one hint there, or at
/// the line's end for facts no expression spells.
pub struct Group {
    pub at: (usize, usize),
    /// Each verb's glyph with the count of its facts here in superscript.
    pub label: String,
    /// Per verb its title and a paragraph per fact and fix. A client adds the link `more` names.
    pub hover: String,
    pub more: More,
}

/// The groups of `rows`, line by line: one after each expression a fact is about, where the
/// facts whose expressions end there share it, and one at the line's end for facts no
/// expression spells and rows with no facts. `proofs` is the traced analysis's
/// ([`Analysis::proofs`]), empty where none ran, and `link` a line number as Markdown.
pub fn groups(
    rows: &[Row],
    src: &str,
    proofs: &[CheckProof],
    link: &dyn Fn(usize) -> String,
) -> Vec<Group> {
    let mut out = Vec::new();
    for line in rows.chunk_by(|a, b| a.line == b.line) {
        let mut ends: Vec<(usize, usize)> = (line.iter())
            .flat_map(|r| r.spans.iter().map(|s| s.end))
            .collect();
        ends.sort_unstable();
        ends.dedup();
        for at in ends.into_iter().map(Some).chain([None]) {
            let (mut label, mut parts, mut more) = (String::new(), Vec::new(), More::Costs);
            for row in line {
                let Some((g, items, depth)) = &row.of else {
                    if at.is_none() {
                        label += &row.glyph;
                        parts.push(row.hover.clone());
                    }
                    continue;
                };
                let items: Vec<(&CostItem, usize)> = (items.iter())
                    .map(|i| (i, i.spans.iter().filter(|s| place(s) == at).count()))
                    .filter(|(_, n)| *n > 0)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let count: usize = items.iter().map(|(_, n)| n).sum();
                label += &format!("{}{}", g.glyph, superscript(count));
                // Beside a check that stays, `no check needed` would read as its opposite.
                let title = match g.verb == PROOFS[0] && more == More::Reason {
                    true if count == 1 => "The other check is always safe",
                    true => "The other checks are always safe",
                    false => g.title,
                };
                let mut text = say(g, title, &items, *depth);
                if g.verb == PROOFS[0] {
                    let here: Vec<&CheckProof> = (proofs.iter())
                        .filter(|p| p.line == row.line && place(&p.span) == at)
                        .collect();
                    text += &grounds(&here, link);
                }
                parts.push(text);
                more = more.min(row.more);
            }
            if !parts.is_empty() {
                out.push(Group {
                    at: at.unwrap_or_else(|| line_end(src, line[0].line)),
                    label,
                    hover: parts.join("\n\n"),
                    more,
                });
            }
        }
    }
    out
}

/// All `vyrn why` says of 1-based `line`: each cost and each reason in full, then every step of
/// each proof. `None` where the line has neither.
pub fn in_full(analysis: &Analysis, line: usize) -> Option<String> {
    let costs = (analysis.cost.iter().flat_map(|f| &f.lines))
        .filter(|r| r.line == line && !PROOFS.contains(&r.verb))
        .map(|r| r.text.clone());
    let proofs = (analysis.proofs.iter()).filter(|p| p.line == line);
    let parts: Vec<String> = costs.chain(proofs.map(|p| p.text.clone())).collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}
