//! Generation machinery: the splice rule, the
//! `Code` rope, its renderer and span table, the `lex` token literal, the span
//! `syntaxParser` answers, the sandbox's
//! path rule, `moduleInterface`'s reflection, and the seam the driver installs
//! the generation engine through. Nothing here walks a tree: each function
//! takes a resolver, a path or a source, and returns an `Expr` or a `String`.

use crate::ast::{Expr, Id, Name, Program};
use crate::diagnostics::Diagnostic;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// A 1-based line and column, ordered as the source is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

/// Who wrote a span of generated code. A quote's text is written by the module
/// that holds the `vyrn"..."`, at the part's position there; a `String`, number
/// or `Bool` a hole turns into code is the call site's data. A generator cannot
/// name an author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Author {
    File { key: Arc<str>, at: Pos },
    CallSite,
}

/// Where a diagnostic inside a span shows: a path relative to the importing
/// module and a position (`at`, `codeAt`). It never changes the author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub path: Arc<str>,
    pub at: Pos,
}

/// What a span holds, beyond its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Code: a quote's text, which a hole re-indents, or the call site's data.
    Code,
    /// Input `codeAt` copied, byte for byte: never re-indented.
    Copied,
    /// One report `diag` wrote, its text `<severity> <anchor> <message>`: the
    /// loader reads it as a diagnostic, and only from a span of this kind. It
    /// writes no text into the module.
    Diag,
}

/// One span of a `Code` value: its text, its author, where its errors show,
/// and its kind.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub author: Author,
    pub shown: Option<Shown>,
    pub kind: Kind,
}

/// A `Code` value: a rope of spans. Concatenation is a node, so a loop of
/// `acc = acc + piece` is linear.
#[derive(Debug)]
pub enum Rope {
    Leaf(Vec<Span>),
    Cat(Arc<Rope>, Arc<Rope>),
}

impl Rope {
    /// The spans in order. The walk keeps its own stack: a loop's accumulator is
    /// a left spine as deep as the loop ran.
    pub fn spans(&self) -> Vec<&Span> {
        let mut out = Vec::new();
        let mut todo = vec![self];
        while let Some(r) = todo.pop() {
            match r {
                Rope::Leaf(ss) => out.extend(ss),
                Rope::Cat(a, b) => {
                    todo.push(b);
                    todo.push(a);
                }
            }
        }
        out
    }
}

/// One row of a generated module's span table: the byte offset in the module's
/// text where a span starts, its author, and where its errors show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanRow {
    pub offset: usize,
    pub author: Author,
    pub shown: Option<Shown>,
}

/// One report a generator returned: the byte offset in the module's text it
/// stands at, and its [`Kind::Diag`] text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub offset: usize,
    pub line: String,
}

/// What a generator wrote: the module's text, its span table and its reports,
/// each sorted by offset, the key of each grammar whose parser `syntaxParser`
/// wrote into it, in call order, and the islands those parsers declare.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Written {
    pub source: String,
    pub spans: Vec<SpanRow>,
    pub reports: Vec<Report>,
    pub grammars: Vec<String>,
    pub islands: Vec<Island>,
}

/// A refinement type a written parser declares, `ty`, whose value start rule
/// `start` of the grammar keyed `grammar` accepts: [`vyrn_syntax::Island`]
/// with its grammar. The loader adds `decls` to the written module only for an
/// importer that spells one of `names`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Island {
    pub ty: String,
    pub grammar: String,
    pub start: String,
    pub names: Vec<String>,
    pub decls: String,
}

impl Written {
    /// The text of `rope`'s code spans, one row per non-empty span, and its
    /// reports.
    pub fn code(rope: &Rope) -> Written {
        let mut w = Written::default();
        for s in rope.spans() {
            let offset = w.source.len();
            match s.kind {
                Kind::Diag => w.reports.push(Report {
                    offset,
                    line: s.text.clone(),
                }),
                _ if s.text.is_empty() => {}
                _ => {
                    w.spans.push(SpanRow {
                        offset,
                        author: s.author.clone(),
                        shown: s.shown.clone(),
                    });
                    w.source.push_str(&s.text);
                }
            }
        }
        w
    }
}

/// Renders a `Code` value to source text (`render`): the text of its code
/// spans. A report writes none.
pub fn render_code(rope: &Rope) -> String {
    let spans = rope.spans().into_iter();
    spans
        .filter(|s| s.kind != Kind::Diag)
        .map(|s| s.text.as_str())
        .collect()
}

/// A value in a code-quote hole, as the splice rule reads it.
///
/// The six cases are the six `vyrn_codegen::TAG_*` values, because a compiled
/// generator names them across the wall: a seventh on either side would be a
/// tag the other cannot handle.
#[derive(Debug, Clone)]
pub enum Spliced {
    Str(String),
    Code(Arc<Rope>),
    Bool(bool),
    /// Any integer width, sign-extended to 64 bits; `signed` picks the decimal
    /// rendering.
    Int {
        v: i64,
        signed: bool,
    },
    F64(f64),
    F32(f32),
}

/// Applies the splice rule to a value in a hole: a `Code` or `Name` splices
/// verbatim, keeping its authors, and a `String`, number or `Bool` becomes one
/// literal of the call site's. A quote span of a multi-line `Code` is
/// re-indented to `indent`, the leading whitespace of the hole's line; a span
/// `codeAt` copied never is.
///
/// `indent` ends in a comment prefix when the hole stands in a line or doc
/// comment (the parser's `continuation`). There every value is plain text of
/// the call site's: a `String` as written, a `Code` as its text, a number or
/// `Bool` as it prints, and each newline continues the comment with `indent`,
/// so the text never leaves it.
///
/// A negative number stands in parentheses outside a comment, because a member
/// or an index after the hole binds tighter than the minus.
///
/// The wasm generation engine applies it host-side, so the escaping and float
/// formatting have one implementation.
pub fn gen_code_splice(val: &Spliced, indent: &str) -> Result<Arc<Rope>, String> {
    let text = |s: String| Ok(Arc::new(Rope::Leaf(vec![Span::data(s)])));
    if !indent.trim().is_empty() {
        let plain = match val {
            Spliced::Str(s) => s.clone(),
            Spliced::Code(rope) => rope.spans().iter().map(|s| s.text.as_str()).collect(),
            scalar => literal(scalar)?,
        };
        let plain = plain.replace("\r\n", "\n").replace('\r', "\n");
        return text(plain.replace('\n', &format!("\n{indent}")));
    }
    match val {
        Spliced::Code(rope) if indent.is_empty() => Ok(rope.clone()),
        Spliced::Code(rope) => Ok(Arc::new(Rope::Leaf(reindented(rope, indent)))),
        Spliced::Str(s) => text(escape_string_literal(s)),
        scalar => text(match literal(scalar)? {
            negative if negative.starts_with('-') => format!("({negative})"),
            other => other,
        }),
    }
}

/// A number or `Bool` as source spells it. `NaN` and `inf` have no Vyrn literal,
/// so a non-finite value fails here, not later as a module that cannot parse.
fn literal(val: &Spliced) -> Result<String, String> {
    Ok(match val {
        Spliced::Int { v, signed: true } => v.to_string(),
        Spliced::Int { v, signed: false } => (*v as u64).to_string(),
        Spliced::F64(f) if f.is_finite() => splice_float(f.to_string()),
        Spliced::F32(f) if f.is_finite() => splice_float(f.to_string()),
        Spliced::F64(f) => return Err(not_finite(f)),
        Spliced::F32(f) => return Err(not_finite(f)),
        Spliced::Bool(b) => b.to_string(),
        Spliced::Str(_) | Spliced::Code(_) => unreachable!("text is no scalar"),
    })
}

fn not_finite(f: &dyn std::fmt::Display) -> String {
    format!("cannot splice non-finite float {f} into a code quote")
}

/// The spans of `rope` with `indent` after each newline of a quote span that
/// another line follows. A blank line stays blank.
fn reindented(rope: &Rope, indent: &str) -> Vec<Span> {
    let spans = rope.spans();
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for (i, s) in spans.iter().enumerate() {
        let quote = s.kind == Kind::Code && matches!(s.author, Author::File { .. });
        if !quote {
            out.push((*s).clone());
            continue;
        }
        // The first character after this span, which decides a final newline.
        let after = spans[i + 1..].iter().find_map(|n| n.text.chars().next());
        let mut text = String::with_capacity(s.text.len());
        let mut chars = s.text.chars().peekable();
        while let Some(c) = chars.next() {
            text.push(c);
            let next = chars.peek().copied().or(after);
            if c == '\n' && next.is_some_and(|n| n != '\n') {
                text.push_str(indent);
            }
        }
        out.push(Span {
            text,
            ..(*s).clone()
        });
    }
    out
}

/// Returns `s` as a `Name` span, or why it is not one: a `Name` is one Vyrn identifier or
/// reserved word. A reserved word names a field alone, so the parse of the generated code
/// refuses it anywhere else.
pub fn name_span(s: &str) -> Result<Span, String> {
    match is_field_name(s) {
        true => Ok(Span::data(s.to_string())),
        false => Err(format!("`name` needs one identifier, and {s:?} is not one")),
    }
}

/// Returns the `Diag` span of one report, `<severity> <anchor> <message>`. The
/// loader splits it at whitespace, and a report is one line.
pub fn diag_span(severity: &str, anchor: &str, message: &str) -> Result<Span, String> {
    let line = format!("{severity} {anchor} {message}");
    if line.contains(['\n', '\r']) {
        return Err(format!("a report is one line, and {line:?} is not"));
    }
    Ok(Span {
        kind: Kind::Diag,
        ..Span::data(line)
    })
}

/// What a grammar is written as: its parser (`syntaxParser`), or the reports of
/// its refusals (`syntaxReporter`) with the bytes of its `<stem>.errors/en.json`
/// ([`catalogue_of`]) as the run read them, `None` where it has none.
pub enum Writes<'a> {
    Parser,
    Report(Option<&'a [u8]>),
}

/// Returns what `syntaxParser` or `syntaxReporter` answers for the grammar at
/// `path`, whose `bytes` the run read, `None` when it could not: the module
/// `writes` names as code by module `key`, or a report at the place the grammar
/// or its catalogue goes wrong; with a parser's islands, whose grammar the
/// caller fills in.
pub fn syntax_span(
    key: &str,
    path: &str,
    bytes: Option<&[u8]>,
    writes: Writes<'_>,
) -> Result<(Span, Vec<Island>), String> {
    let report = |at: String, sentence: &str| {
        diag_span("error", &at, &sentence.replace('\n', " ")).map(|s| (s, Vec::new()))
    };
    let Some(bytes) = bytes else {
        return report(format!("{path}:1:1"), "cannot read this grammar");
    };
    let Ok(src) = std::str::from_utf8(bytes) else {
        return report(format!("{path}:1:1"), "a grammar is UTF-8 text");
    };
    let sentences = match writes {
        Writes::Parser => None,
        Writes::Report(None) => Some(Default::default()),
        Writes::Report(Some(bytes)) => match sentences_of(bytes) {
            Ok(sentences) => Some(sentences),
            Err(why) => {
                let at = catalogue_of(path).unwrap_or_default();
                return report(format!("{at}:1:1"), &why);
            }
        },
    };
    let written = vyrn_syntax::load(src).and_then(|g| match &sentences {
        None => vyrn_syntax::parser(&g).map(|(text, islands)| {
            let island = |i: vyrn_syntax::Island| Island {
                ty: i.ty,
                grammar: String::new(),
                start: i.start,
                names: i.names,
                decls: i.decls,
            };
            (text, islands.into_iter().map(island).collect())
        }),
        Some(sentences) => vyrn_syntax::report(&g, path, sentences).map(|t| (t, Vec::new())),
    });
    match written {
        Ok((text, islands)) => Ok((
            Span {
                text,
                author: Author::File {
                    key: Arc::from(key),
                    at: Pos { line: 1, col: 1 },
                },
                shown: None,
                kind: Kind::Code,
            },
            islands,
        )),
        Err(e) => report(format!("{path}:{}:{}", e.line, e.col), &e.sentence),
    }
}

/// The sentences of a grammar's catalogue, a JSON object of strings by key, or
/// why the bytes are no such object.
fn sentences_of(bytes: &[u8]) -> Result<std::collections::BTreeMap<String, String>, String> {
    use crate::schema::Json;
    let text = std::str::from_utf8(bytes).map_err(|_| "a catalogue is UTF-8 text".to_string())?;
    let Json::Obj(members) = crate::schema::parse_json(text)? else {
        return Err("a catalogue is a JSON object of sentences by row".to_string());
    };
    (members.into_iter())
        .map(|(k, v)| match v {
            Json::Str(s) => Ok((k, s)),
            _ => Err(format!(
                "the catalogue's `{k}` is no sentence: a sentence is a JSON string"
            )),
        })
        .collect()
}

/// The resolver key of the catalogue beside the grammar at `key`:
/// `<stem>.errors/en.json` for `<stem>.syntax`.
pub fn catalogue_of(key: &str) -> Option<String> {
    Some(format!("{}.errors/en.json", key.strip_suffix(".syntax")?))
}

/// Returns the span `codeAt` copies: `text`, which must stand at `line:col`
/// (1-based) of `bytes`, the input at resolver key `key` that the generator
/// read, written by that input. `path` is the generator's spelling, which its
/// errors show under.
pub fn copied_span(
    key: &str,
    path: &str,
    bytes: &[u8],
    (line, col): (usize, usize),
    text: &str,
) -> Result<Span, String> {
    let at = Pos { line, col };
    let held = String::from_utf8_lossy(bytes);
    let start = held
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum::<usize>();
    let rest = &held[start.min(held.len())..];
    let from = rest
        .char_indices()
        .nth(col.saturating_sub(1))
        .map(|(i, _)| i);
    match from.is_some_and(|i| rest[i..].starts_with(text)) && line >= 1 && col >= 1 {
        true => Ok(Span {
            text: text.to_string(),
            author: Author::File {
                key: Arc::from(key),
                at,
            },
            shown: Some(Shown {
                path: Arc::from(path),
                at,
            }),
            kind: Kind::Copied,
        }),
        false => Err(format!(
            "`codeAt` was given text that `{path}` does not hold at {line}:{col}"
        )),
    }
}

/// `rope` with every span's errors shown at `path:line:col`: `at` moves where
/// an error shows, never the author.
pub fn shown_at(rope: &Rope, path: &str, (line, col): (usize, usize)) -> Rope {
    let shown = Shown {
        path: Arc::from(path),
        at: Pos { line, col },
    };
    Rope::Leaf(
        rope.spans()
            .into_iter()
            .map(|s| Span {
                shown: Some(shown.clone()),
                ..s.clone()
            })
            .collect(),
    )
}

/// Returns shortest-roundtrip float digits as plain decimal text. `Display`
/// never uses an exponent, which the lexer cannot read, and an integral value
/// gets `.0` so it lexes as a float.
fn splice_float(digits: String) -> String {
    if digits.contains('.') {
        digits
    } else {
        format!("{digits}.0")
    }
}

/// Escapes a `String` into a Vyrn string literal, quotes included, with the
/// escapes the lexer decodes (`\n \t \r \" \\`).
pub(crate) fn escape_string_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\u{0}"),
            // `{` is an ordinary character: a backslash before it is already doubled,
            // so it cannot open a hole.
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Returns whether `s` is one Vyrn identifier and no reserved word, decided by the lexer.
pub(crate) fn is_bare_identifier(s: &str) -> bool {
    matches!(one_word(s), Some(crate::lexer::Tok::Ident(_)))
}

/// Returns whether `s` is one Vyrn identifier or reserved word, which names a field.
pub(crate) fn is_field_name(s: &str) -> bool {
    one_word(s).is_some()
}

/// The token of `s` where it is one word and nothing else.
fn one_word(s: &str) -> Option<crate::lexer::Tok> {
    use crate::lexer::Tok;
    let mut toks = crate::lexer::lex(s).ok()?;
    let spelled = match &toks[0].tok {
        Tok::Ident(n) => n == s,
        t => t.keyword_text() == Some(s),
    };
    // The word, and then `Eof`.
    (spelled && toks.len() == 2).then(|| toks.swap_remove(0).tok)
}

/// What a structured builtin answers: an array of the record `of`, one row after
/// another, each a cell per name of `fields`. A generator lexes megabytes, so the
/// rows are not a literal, which would name every field of every token.
pub struct Rows {
    pub of: &'static str,
    pub fields: &'static [&'static str],
    pub cells: Vec<Cell>,
}

/// One field of one of the [`Rows`].
pub enum Cell {
    Int(i64),
    Str(Cow<'static, str>),
    /// An `Array<Int64>`.
    Ints(Vec<usize>),
}

/// Returns the `lex` token list as rows of `Token`, which the wasm generation
/// engine encodes for the guest.
pub fn gen_lex_tokens(source: &str) -> Rows {
    let cells = lexed(source)
        .into_iter()
        .flat_map(|(kind, text, line, col, start)| {
            [
                Cell::Str(kind.into()),
                Cell::Str(text.into()),
                Cell::Int(line),
                Cell::Int(col),
                Cell::Int(start),
            ]
        });
    Rows {
        of: "Token",
        fields: &["kind", "text", "line", "col", "start"],
        cells: cells.collect(),
    }
}

/// Returns the `testImports` answer as an `Array<Int64>` literal: the lines of
/// the imports [`crate::parser::test_only_imports`] finds, in source order. A
/// source that does not lex has none.
pub fn gen_test_imports_lit(source: &str) -> Expr {
    let toks = crate::lexer::lex(source).unwrap_or_default();
    let mut lines: Vec<usize> = (crate::parser::test_only_imports(&toks).into_iter())
        .map(|(line, _)| line)
        .collect();
    lines.sort_unstable();
    Expr::ArrayLit {
        id: Id::NEW,
        elems: lines.into_iter().map(|l| Expr::int(l as i64)).collect(),
        line: 0,
    }
}

/// Returns the `codeRuns` list as rows of `CodeRun`. A source that does not lex
/// has no runs, so it shows with no colour.
pub fn gen_code_runs(source: &str) -> Rows {
    let runs = crate::classify::code_runs(source).unwrap_or_default();
    let cells = runs.into_iter().flat_map(|r| {
        [
            Cell::Int(r.start as i64),
            Cell::Int(r.stop as i64),
            Cell::Str(r.class.css().into()),
        ]
    });
    Rows {
        of: "CodeRun",
        fields: &["start", "stop", "class"],
        cells: cells.collect(),
    }
}

/// Returns the `vyrnModule` or `vyrnType` answer as rows of `VyrnNode`.
pub fn gen_vyrn_nodes(source: &str, start: crate::recognizer::Start) -> Rows {
    let nodes = crate::reader::read(source, start).into_iter();
    let cells = nodes.flat_map(|n| {
        [
            Cell::Str(n.rule.into()),
            Cell::Int(n.start as i64),
            Cell::Int(n.stop as i64),
            Cell::Ints(n.kids),
        ]
    });
    Rows {
        of: "VyrnNode",
        fields: &["rule", "start", "stop", "kids"],
        cells: cells.collect(),
    }
}

/// Runs the lexer over `source` as `(kind, text, line, col, byte start)` rows: the one
/// place the `lex` builtin's token list is decided. A source that does not lex is one
/// `error` row: the refusal's sentence, where it sits.
pub(crate) fn lexed(source: &str) -> Vec<(&'static str, String, i64, i64, i64)> {
    let scan = match crate::lexer::scan(source) {
        Ok(scan) => scan,
        Err(d) => {
            let start = crate::lexer::offset_of(source, d.line, d.col);
            let row = (d.line as i64, d.col as i64, start as i64);
            return vec![("error", d.message, row.0, row.1, row.2)];
        }
    };
    let starts: Vec<usize> = (scan.items.iter())
        .filter(|i| !matches!(i.kind, crate::lexer::TrivKind::Comment))
        .map(|i| i.span.start)
        .collect();
    (crate::lexer::tokens(scan).iter().zip(starts))
        .filter(|(t, _)| !matches!(t.tok, crate::lexer::Tok::Eof))
        .map(|(t, start)| {
            let (kind, text) = crate::lexer::token_name_and_text(&t.tok);
            (kind, text, t.line as i64, t.col as i64, start as i64)
        })
        .collect()
}

impl Span {
    /// Text the call site supplied as data, with no position.
    pub fn data(text: String) -> Span {
        Span {
            text,
            author: Author::CallSite,
            shown: None,
            kind: Kind::Code,
        }
    }
}

/// One generation read: the resolved key (a file, or a directory with a
/// trailing `/`) and its content, `None` when the read failed. A failure is
/// recorded too: "0 examples" stops being right when `examples/` appears.
pub type GenRead = (String, Option<Vec<u8>>);

/// A generator's result: what it wrote, and the inputs it read, which the
/// loader folds into the cache key.
pub struct GenOutput {
    pub written: Written,
    pub reads: Vec<GenRead>,
}

/// Everything a generation run needs from the loader.
pub struct GenInputs<'a> {
    /// The engine that runs the generator, and every generator its loads
    /// reach; `None` fails each run.
    pub engine: Option<&'a GenEngine>,
    pub resolver: &'a dyn crate::loader::ModuleResolver,
    /// The load options (std root, manifest aliases), so `moduleInterface` can
    /// link the reflected module's imports.
    pub opts: &'a crate::loader::LoadOptions,
    /// The key of the module that holds the generator.
    pub module: String,
    /// What the generator may read, and how its module spells it.
    pub scope: Scope,
    /// The directory `appPath` answers relative to: the manifest's, or without
    /// one the entry file's (`loader::project_dir`).
    pub project: String,
    /// Step budget and output-size cap.
    pub fuel: u64,
    pub max_output: usize,
    /// A fingerprint of the generator's module closure (its keys and content
    /// hashes), or `None` when the closure holds a generated module no resolver
    /// can re-read. An engine that caches compiled generators keys on it instead
    /// of hashing the whole program.
    pub sources_fingerprint: Option<String>,
    /// The literals a gen fn's leading parameters receive, in order: a
    /// `toJson` generator's `TypeArg`, or an annotation's `TypeCode` and
    /// `ModuleInterface`. Empty for an import target.
    pub reflected: Vec<Expr>,
    /// Whether the program passed its check. An unchecked program runs only
    /// from a compiled module the engine already holds for
    /// `sources_fingerprint`; otherwise the engine answers
    /// [`GenError::Unchecked`].
    pub checked: bool,
}

/// Answers `appPath` for the argument `arg`: the resolver key `resolved` spelled from
/// `project`, which is empty for the working directory. A key outside the project answers
/// as spelled when the spelling is one of `aliased`, such as a path under `std/`. On
/// Windows the comparison folds ASCII case.
///
/// # Errors
///
/// The trap message for any other key outside `project`: an answer there
/// would spell the machine's layout.
pub fn app_path(
    project: &str,
    aliased: &[(String, String)],
    std_root: Option<&str>,
    arg: &str,
    resolved: &str,
) -> Result<String, String> {
    // The key is normalized, so a project found through `..` is too.
    let project = &crate::loader::normalize(project);
    // A key is as relative as the path the CLI was handed, and the manifest's
    // directory may be absolute: the key is then spelled from the working
    // directory, which need not be the project's.
    let absolute = crate::audience::is_absolute;
    let cwd = std::env::current_dir().ok();
    let key = match cwd.filter(|_| absolute(project) && !absolute(resolved)) {
        Some(dir) => {
            let dir = dir.to_string_lossy().replace('\\', "/");
            crate::loader::normalize(&format!("{dir}/{resolved}"))
        }
        None => resolved.to_string(),
    };
    let fold = |s: &str| {
        if cfg!(windows) {
            s.to_ascii_lowercase()
        } else {
            s.to_string()
        }
    };
    let base = fold(project.trim_end_matches('/'));
    let under = fold(&key);
    let spelled =
        || in_std_or_alias(aliased, std_root, arg).map(|_| crate::loader::normalize_key(arg));
    if base.is_empty() {
        let outside = project.is_empty() && (absolute(&key) || key.starts_with("../"));
        if let Some(spelling) = spelled().filter(|_| outside) {
            return Ok(spelling);
        }
        return Ok(key.trim_start_matches('/').to_string());
    }
    let rel = under
        .strip_prefix(&base)
        .and_then(|r| r.strip_prefix('/'))
        .map(|r| key[key.len() - r.len()..].to_string());
    rel.or_else(spelled).ok_or_else(|| {
        format!("`appPath` answers only a path inside the project `{project}`, and `{resolved}` is outside it")
    })
}

/// The key `arg` resolves to when it lies under `std/` or under an alias.
fn in_std_or_alias(
    aliased: &[(String, String)],
    std_root: Option<&str>,
    arg: &str,
) -> Option<String> {
    crate::loader::std_input(arg, std_root)
        .or_else(|| under_alias(aliased, arg).map(|(key, rest)| format!("{key}{rest}")))
}

/// The key of the alias whose spelling `arg` is or lies under, and the rest of `arg`.
fn under_alias<'a>(aliased: &'a [(String, String)], arg: &'a str) -> Option<(&'a str, &'a str)> {
    aliased.iter().find_map(|(spelling, key)| {
        let rest = arg.strip_prefix(spelling.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then_some((key.as_str(), rest))
    })
}

/// What the generator a module calls may read, and how that module spells it.
#[derive(Clone, Default)]
pub struct Scope {
    /// The importing module's directory: the base for relative paths.
    pub importer_dir: String,
    /// Resolved path prefixes the generator may read under: its constant path
    /// arguments. A read under std needs none.
    pub allowed: Vec<String>,
    /// The constant path arguments that name a manifest dependency, with the
    /// module key the import map resolves each to, so a read reaches
    /// the pinned bytes. Each key is also in `allowed`, so an alias is a second
    /// spelling of a declared root, not a new root.
    pub aliased: Vec<(String, String)>,
    /// The folders a module that is not the project's own may read in, whatever its
    /// arguments say. Empty for the project's own module.
    pub held: Vec<String>,
}

/// Whether the key `path` is `root` or lies under it. The working directory's own key is
/// empty: a path lies under it unless it is absolute or starts with `..`. A remote key keeps
/// the `..` that climb out of its base, and lies under nothing then.
pub(crate) fn under(root: &str, path: &str) -> bool {
    let climbs = |p: &str| p == ".." || p.starts_with("../");
    match root {
        "" => !crate::audience::is_absolute(path) && !climbs(path),
        _ => (path.strip_prefix(root.trim_end_matches('/'))).is_some_and(|rest| {
            rest.is_empty() || rest.strip_prefix('/').is_some_and(|r| !climbs(r))
        }),
    }
}

impl Scope {
    /// Resolves a mediated path argument against the importer's directory and checks that it
    /// stays under one of the generator's declared input roots, or under `std_root`: std is
    /// the toolchain's own text, and a component folder there calls another. A link counts
    /// as the file it names. Returns the resolver key, or the scoping trap message.
    ///
    /// An argument in `aliased`, or a path under one, resolves by the key the loader gave
    /// that spelling: a lock-pinned remote key, or a path under the manifest's directory,
    /// which path arithmetic cannot reach. The input-root check still decides on
    /// the resolved key. The wasm generation engine mediates its host imports with this
    /// same rule.
    pub fn key(
        &self,
        resolver: &dyn crate::loader::ModuleResolver,
        std_root: Option<&str>,
        arg: &str,
    ) -> Result<String, String> {
        let resolved = match in_std_or_alias(&self.aliased, std_root, arg) {
            Some(key) => crate::loader::normalize_key(&key),
            None => crate::loader::joined(&self.importer_dir, arg),
        };
        let std = std_root.map(crate::loader::normalize);
        if std.is_some_and(|root| under(&root, &resolved)) {
            return Ok(resolved);
        }
        // What the disk has there, where the resolver serves a disk and it has anything.
        let at = resolver.real(&resolved);
        let holds = |root: &String| {
            under(root, &resolved)
                && (at.as_ref().zip(resolver.real(root))).is_none_or(|(at, root)| under(&root, at))
        };
        if !self.allowed.iter().any(holds) {
            return Err(format!(
                "generator read `{arg}` escapes its declared inputs ({}) \u{2014} a generator may \
                 only read under its constant path arguments and `std`",
                self.allowed.join(", ")
            ));
        }
        let within = |root: &String| match at.as_ref().zip(resolver.real(root)) {
            Some((at, root)) => under(&root, at),
            None => under(root, &resolved),
        };
        let pinned = |(_, key): &(String, String)| under(key, &resolved);
        if !self.held.is_empty()
            && !self.held.iter().any(within)
            && !self.aliased.iter().any(pinned)
        {
            return Err(format!(
                "generator read `{arg}` leaves the package that asks for it ({}) \u{2014} only a \
                 module of the project may name a file anywhere",
                self.held.join(", ")
            ));
        }
        Ok(resolved)
    }
}

/// Serves `moduleInterface(path)` and `moduleCode(path)`, as `kind` picks:
/// reads the module, links it to follow its type closure, and builds its
/// literal. Every module the link touched is appended to `reads`, so editing
/// a closure type's defining file misses the generator cache. The wasm
/// generation engine serves both imports from here.
pub fn gen_module_lit(
    kind: crate::schema_reflect::Reflect,
    engine: Option<&GenEngine>,
    resolver: &dyn crate::loader::ModuleResolver,
    opts: &crate::loader::LoadOptions,
    scope: &Scope,
    reads: &mut Vec<GenRead>,
    path: &str,
) -> Result<Expr, String> {
    // Resolve like a module specifier (`.vyrn` appended), scoped like
    // `readFile`. A manifest dependency keeps its spelling: its target already
    // carries the extension.
    let spec = if path.ends_with(".vyrn")
        || path.ends_with(".json")
        || (scope.aliased.iter()).any(|(spelling, _)| spelling == path)
    {
        path.to_string()
    } else {
        format!("{path}.vyrn")
    };
    let resolved = scope.key(resolver, opts.std_root.as_deref(), &spec)?;
    if opts.nest.importers.contains(&resolved) {
        return Err(format!(
            "`{}` cannot reflect `{path}`, because `{path}` imports this generator",
            kind.builtin()
        ));
    }
    let source = resolver.read(&resolved).map_err(|e| {
        format!(
            "{} {}: {e}",
            kind.builtin(),
            crate::trap::io_at("readerr", &path)
        )
    })?;
    reads.push((resolved.clone(), Some(source.clone().into_bytes())));

    linked_module_lit(
        kind,
        engine,
        resolver,
        opts,
        &scope.importer_dir,
        path,
        &resolved,
        &source,
        reads,
    )
    .map_err(|diags| {
        let d = diags.first();
        let where_ = d
            .and_then(|d| d.file.clone())
            .map(|f| format!(" ({f})"))
            .unwrap_or_default();
        let msg = d
            .map(|d| d.message.clone())
            .unwrap_or_else(|| "load failed".to_string());
        format!("{} `{path}`{where_}: {msg}", kind.builtin())
    })
}

/// Links `source` (the module at `resolved`) to follow its type closure and
/// builds the literal `kind` names, as its builtin does. `path` is the
/// spelling the reflected module's own types keep. Every other module the
/// link read is appended to `reads`. A module that does not link yields the
/// loader's diagnostics.
pub fn linked_module_lit(
    kind: crate::schema_reflect::Reflect,
    engine: Option<&GenEngine>,
    resolver: &dyn crate::loader::ModuleResolver,
    opts: &crate::loader::LoadOptions,
    importer_dir: &str,
    path: &str,
    resolved: &str,
    source: &str,
    reads: &mut Vec<GenRead>,
) -> Result<Expr, Vec<Diagnostic>> {
    // Link the module so the closure walk sees types declared in its imports.
    // A recording resolver adds every file the link reads to the cache inputs.
    let rec = crate::loader::RecordingResolver::new(resolver);
    let mut program = crate::loader::load(source, resolved, opts, &rec, engine)?;
    // Two modules may each export a type of one written name; a reflection
    // spells a type by that name, so two in its closure have no spelling apart.
    let mut by_written: HashMap<&str, &Option<crate::ast::Name>> = HashMap::new();
    let reflected = crate::schema_reflect::reflected_types(&program);
    for t in reflected.into_iter().filter(|t| !t.name.contains('$')) {
        let spelled = program.spellings.decls.get(&t.name);
        let written = spelled.map_or(t.name.as_str(), |(w, _)| w.as_str());
        match by_written.insert(written, &t.module) {
            Some(first) if first != &t.module => {
                let key =
                    |m: &Option<crate::ast::Name>| m.as_deref().unwrap_or(resolved).to_string();
                let (first, second) = (key(first), key(&t.module));
                let rule = crate::rules::rule!(DeclaredByBoth, name = written, first, second);
                return Err(vec![Diagnostic::refusal(t.line, 0, "load", rule)]);
            }
            _ => {}
        }
    }
    name_as_written(&mut program);
    // The link's reads, kept as text for the origin index: the AST has no name
    // columns, so the lexer supplies them (see `Origins`).
    let mut origin_src: Vec<(Option<crate::ast::Name>, String, String)> =
        vec![(None, resolved.to_string(), source.to_string())];
    for (p, s) in rec.into_reads() {
        // The root module was recorded above.
        if p != resolved {
            origin_src.push((Some(p.as_str().into()), p.clone(), s.clone()));
            reads.push((p, Some(s.into_bytes())));
        }
    }

    // One import specifier per declaring module, so a generator can
    // import a closure type from the module that declares it. The reflected
    // module's own types keep the generator's argument spelling.
    let mut specifiers: HashMap<Option<Name>, String> = HashMap::new();
    specifiers.insert(None, path.to_string());
    for t in &program.type_decls {
        if let Some(key) = &t.module {
            specifiers.entry(Some(key.clone())).or_insert_with(|| {
                crate::loader::import_specifier(importer_dir, key, opts.std_root.as_deref())
            });
        }
    }
    let origins = crate::schema_reflect::Origins::new(
        origin_src
            .iter()
            .map(|(k, f, s)| (k.clone(), f.as_str(), s.as_str())),
    );
    Ok(crate::schema_reflect::module_lit(
        &program,
        &specifiers,
        &origins,
        kind,
    ))
}

/// Gives each type a reflection of `program` lists the name its module wrote, where the link
/// gave it another. A declaration that has that name takes the other one.
fn name_as_written(program: &mut crate::ast::Program) {
    let mut names: HashMap<String, String> = HashMap::new();
    for t in crate::schema_reflect::reflected_types(program) {
        let written = program.spellings.written(&t.name);
        if written != t.name && !t.name.contains('$') {
            names.insert(t.name.clone(), written.to_string());
        }
    }
    if names.is_empty() {
        return;
    }
    for t in &program.type_decls {
        let taken = (names.iter())
            .find(|(_, w)| **w == t.name)
            .map(|(l, _)| l.clone());
        if let Some(linked) = taken.filter(|_| !names.contains_key(&t.name)) {
            names.insert(t.name.clone(), linked);
        }
    }
    // A type of a field is declared as `Name.field`.
    let other = |n: &str| {
        let (head, field) = n.split_once('.').map_or((n, None), |(h, f)| (h, Some(f)));
        let new = names.get(head)?;
        Some(field.map_or_else(|| new.clone(), |f| format!("{new}.{f}")))
    };
    let heads = |ty: &mut crate::ast::Type| {
        crate::loader::type_heads_mut(ty, &mut |n| {
            if let Some(new) = other(n) {
                *n = new.into();
            }
        })
    };
    let annotated = |a: &mut crate::ast::Annotation| {
        if let Expr::Var { name, .. } | Expr::StructLit { name, .. } | Expr::Call { name, .. } =
            &mut a.expr
        {
            if let Some(new) = other(name) {
                *name = new;
            }
        }
    };
    for t in &mut program.type_decls {
        if let Some(new) = other(&t.name) {
            t.name = new;
        }
        heads(&mut t.base);
        t.members.iter_mut().for_each(heads);
        t.annotations.iter_mut().for_each(annotated);
    }
    let intrinsics = program.intrinsics.iter_mut().flatten();
    for f in program.functions.iter_mut().chain(intrinsics) {
        f.params.iter_mut().for_each(|p| heads(&mut p.ty));
        heads(&mut f.ret);
        f.annotations.iter_mut().for_each(annotated);
    }
    let spellings = std::sync::Arc::make_mut(&mut program.spellings);
    let decls = std::mem::take(&mut spellings.decls);
    spellings.decls = (decls.into_iter())
        .map(|(n, d)| (other(&n).unwrap_or(n), d))
        .collect();
}

/// Why a generation run failed.
pub enum GenError {
    /// The lowering's judgments refused the generator's own program; never
    /// empty.
    Refused(Vec<Diagnostic>),
    /// The run failed: a trap, a decline, or no engine.
    Failed(String),
    /// The engine holds no compiled module for an unchecked program; the caller
    /// checks it and runs again.
    Unchecked,
}

/// The generation engine. It judges the generator's type-checked program
/// with the lowering's judgments, then compiles and runs it. Both need the
/// lowering and codegen, which only the host has, so the host passes the
/// engine into each load and check. `None` means the engine declined the
/// generator.
pub type GenEngine = dyn Fn(
        &Program,
        &str,
        &[crate::consteval::ConstVal],
        &GenInputs<'_>,
    ) -> Option<Result<GenOutput, GenError>>
    + Send
    + Sync;

/// Identifies the running compiler build: the crate version and the hash of
/// the executable's bytes. It names the build's cache directory
/// ([`crate::manifest::gen_build_dir`]), so a persisted generator output,
/// artifact or std entry is reused only by the same build. Computed on the
/// first call, so a process that keys no persisted file never hashes the
/// executable.
pub fn compiler_identity() -> String {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let exe_id = match std::env::current_exe() {
            Ok(exe) => executable_id(&exe),
            // A build that cannot be identified must not reuse outputs across
            // processes. A page has no executable and no process id, and its
            // cache never leaves the page (`vyrn-play`).
            Err(_) if cfg!(target_os = "unknown") => "page".to_string(),
            Err(_) => format!("unknown-{}", std::process::id()),
        };
        format!("{}:{exe_id}", env!("CARGO_PKG_VERSION"))
    })
    .clone()
}

/// The format word that opens an executable's record.
const EXE_TAG: &str = "exe2";

/// The word that opens an executable's hash: the sha256 of its 1 MiB
/// chunks' sha256 hex digests, in order.
const EXE_HASH: &str = "sha256mib:";

/// The executable part of [`compiler_identity`]: the hash of its bytes. A
/// record in the generator cache's `exe/` directory vouches for the hash under the
/// executable's settled stamp, which a stat takes before the read, as for a
/// generator input. A young executable has no stamp and hashes on every run;
/// both runs name one build alike. `VYRN_NO_GEN_CACHE` leaves the record
/// alone: it says what the binary is, not what a generation wrote.
fn executable_id(exe: &std::path::Path) -> String {
    let stamp = crate::manifest::settled_stamp(exe);
    let key = stamp.as_ref().map(|s| {
        let seed = format!("{EXE_TAG}\0{}\0{}", exe.display(), s.0);
        format!("exe-{}", crate::hash::sha256_hex(seed.as_bytes()))
    });
    let records = crate::manifest::gen_cache_dir().join("exe");
    let recorded = key.as_deref().and_then(|k| {
        let text = std::fs::read_to_string(records.join(k)).ok()?;
        exe_record_hash(k, &text).map(str::to_string)
    });
    if let Some(hash) = recorded {
        return hash;
    }
    let Ok(bytes) = std::fs::read(exe) else {
        return format!("unknown-{}", std::process::id());
    };
    let hash = format!("{EXE_HASH}{}", chunked_hash(&bytes));
    if let Some(k) = &key {
        let _ = std::fs::create_dir_all(&records);
        let _ = crate::manifest::write_whole(&records.join(k), exe_record(k, &hash).as_bytes());
    }
    hash
}

/// The hash [`EXE_HASH`] names, of `bytes` in lowercase hex. The chunks
/// hash on many threads: one thread takes 25 ms for a 37 MB executable.
fn chunked_hash(bytes: &[u8]) -> String {
    let chunks: Vec<&[u8]> = bytes.chunks(1 << 20).collect();
    let digests = crate::par::in_parallel(
        &chunks,
        |c| c.len(),
        || (),
        |(), c| crate::hash::sha256_hex(c),
    );
    let parts: Vec<&[u8]> = digests.iter().map(String::as_bytes).collect();
    crate::hash::sha256_hex_of(&parts)
}

/// The record of an executable whose bytes hash to `hash`, under `key`.
fn exe_record(key: &str, hash: &str) -> String {
    let tag = crate::loader::gen_cache_tag(key, hash.as_bytes());
    format!("{EXE_TAG} {tag}\n{hash}")
}

/// The hash a record [`exe_record`] wrote under `key` holds; `None` for a
/// damaged, foreign or other-format record, which reads as a miss.
fn exe_record_hash<'t>(key: &str, text: &'t str) -> Option<&'t str> {
    let (head, hash) = text.split_once('\n')?;
    let tag = head.strip_prefix(EXE_TAG)?.strip_prefix(' ')?;
    (crate::loader::gen_cache_tag(key, hash.as_bytes()) == tag && hash.starts_with(EXE_HASH))
        .then_some(hash)
}

/// Runs `fn_name` in `program` as a generation target on `inputs.engine`,
/// under the sandbox in `inputs`, with the compile-time constants `args`. Returns the
/// module source and the recorded reads, or why the run failed. `program`
/// has passed [`crate::check_and_synthesize`]; the engine judges the rest.
pub fn generate(
    program: &Program,
    fn_name: &str,
    args: &[crate::consteval::ConstVal],
    inputs: GenInputs<'_>,
) -> Result<GenOutput, GenError> {
    let named = program.spellings.written(fn_name);
    // Without an engine no `gen fn` can run, and the error says so.
    let Some(engine) = inputs.engine else {
        return Err(GenError::Failed(format!(
            "cannot run the generator `{named}`: no generation engine is installed"
        )));
    };
    engine(program, fn_name, args, &inputs).unwrap_or_else(|| {
        Err(GenError::Failed(format!(
            "cannot run the generator `{named}`: the installed generation engine declined it"
        )))
    })
}

/// The name a call of a [`Site`] calls: the entry generator `g` writes
/// for `ty`, after [`derive`] prefixes every function `g` wrote.
pub fn derived_name(g: &str, ty: &crate::ast::Type) -> String {
    format!("derive${g}$t{}", crate::types::struct_key(ty))
}

/// What a `derive` generator wrote: its functions and type declarations, each
/// renamed under `derive$g$`, which no source can spell.
pub type Derived = (Vec<crate::ast::Function>, Vec<crate::ast::TypeDecl>);

/// The island type of the pattern of `=~`, which no source can spell.
pub const REGEX_ISLAND: &str = "=~";

/// The island the pattern of `=~` is: `std/regex.syntax` under `std_root`, read
/// from `RegexPattern`.
pub fn regex_island(std_root: &str) -> Island {
    Island {
        ty: REGEX_ISLAND.to_string(),
        grammar: format!("{std_root}/regex.syntax"),
        start: "RegexPattern".to_string(),
        names: Vec::new(),
        decls: String::new(),
    }
}

/// A string literal that crosses into an island type: the module it is
/// written in (`None` the root), the line and column of its opening quote,
/// its decoded text, and the island.
#[derive(Debug, Clone, PartialEq)]
pub struct IslandSite {
    pub module: Option<String>,
    pub line: usize,
    pub col: usize,
    pub text: String,
    pub island: Island,
}

/// The stem of the key of the root an island's report runs from, beside the
/// program's root. No file holds it: a key the loader serves from a string.
const ISLAND_ROOT: &str = ".vyrn-island";

/// Reads the text of each island literal of `sites` with its grammar's written
/// report, `report<Start>Text("", text)`, and returns one refusal per report at
/// the place in the literal's source that the report names, in the
/// catalogue's sentence. A site typed twice is read once. A reader's `row`
/// refusals stay out: the written parser raises only the grammar's own.
pub fn island_verdicts(
    sites: &[IslandSite],
    engine: Option<&GenEngine>,
    linker: Option<crate::symbols::Linker<'_>>,
) -> Vec<Diagnostic> {
    use crate::consteval::ConstVal;
    let mut out = Vec::new();
    let Some((root, opts, resolver)) = linker.filter(|_| !sites.is_empty()) else {
        return out;
    };
    // Beside the program's root, not the grammar, and beside std where that
    // root is a std module: a root in the std tree skims the bodies of the
    // report it writes. The key names the grammar, because a process keeps a
    // generator module by its key.
    let root = crate::loader::normalize(root);
    let std_root = opts.std_root.as_deref();
    let std_dir =
        (std_root.filter(|_| crate::loader::in_std(&root, opts))).map(crate::loader::normalize);
    let beside = std_dir.as_deref().unwrap_or(&root);
    let dir = beside.rsplit_once('/').map_or("", |(d, _)| d);
    let mut seen = std::collections::HashSet::new();
    let mut maps: HashMap<Option<String>, Vec<crate::lexer::LiteralMap>> = HashMap::new();
    for site in sites {
        if !seen.insert((&site.module, site.line, site.col)) {
            continue;
        }
        let spec = crate::loader::import_specifier(dir, &site.island.grammar, std_root);
        let at = format!("{dir}/{ISLAND_ROOT}.{}.vyrn", spec.replace(['/', '.'], "_"));
        let source = format!(
            "import {{ syntaxReport }} from \"std/generator/syntax\"\nimport * as reported from syntaxReport(\"{spec}\")\n"
        );
        let with = crate::loader::WithRoot::new(&at, &source, resolver);
        let name = vyrn_syntax::island_report_fn(&site.island.start);
        let args = [
            ConstVal::Str(String::new()),
            ConstVal::Str(site.text.clone()),
        ];
        let run = crate::loader::run_gen_fn(&at, &at, &name, &args, true, opts, &with, engine);
        let written = match run {
            Ok(w) => w,
            Err(ds) => {
                out.extend(ds.into_iter().take(1));
                continue;
            }
        };
        // Only a report needs its place, and finding it lexes the whole module.
        if written.reports.is_empty() {
            continue;
        }
        let src = resolver.read(site.module.as_deref().unwrap_or(&root)).ok();
        let map = maps.entry(site.module.clone()).or_insert_with(|| {
            (src.as_deref()).map_or(Vec::new(), |s| {
                crate::lexer::literal_maps(s).unwrap_or_default()
            })
        });
        let map = map
            .iter()
            .find(|m| (m.line, m.col) == (site.line, site.col));
        for r in &written.reports {
            let Some((at, sentence)) = report_place(&r.line) else {
                continue;
            };
            let place = match (decoded_offset(&site.text, at), map, &src) {
                (Some(d), Some(m), Some(s)) => crate::lexer::line_col(s, m.source(d)),
                _ => (site.line, site.col),
            };
            let rule = crate::rules::rule!(IslandRow, sentence);
            let d = Diagnostic::refusal(place.0, place.1, "check", rule);
            out.push(d.in_file(site.module.clone()));
        }
    }
    out
}

/// The 1-based line and byte column, and the sentence, of a report line
/// `error :<line>:<col> <sentence>` that a report with an empty path writes.
fn report_place(line: &str) -> Option<((usize, usize), String)> {
    let (_, rest) = line.split_once(' ')?;
    let (anchor, sentence) = rest.split_once(' ')?;
    let mut parts = anchor.rsplitn(3, ':');
    let col = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    Some(((line, col), sentence.to_string()))
}

/// The byte offset of 1-based `line` and byte column `col` of `text`, or
/// `None` past its end.
fn decoded_offset(text: &str, (line, col): (usize, usize)) -> Option<usize> {
    let start: usize = (text.split_inclusive('\n').take(line.checked_sub(1)?))
        .map(str::len)
        .sum();
    let at = start + col.checked_sub(1)?;
    (at <= text.len()).then_some(at)
}

/// A call of a function that a generator writes for each type, such as `toJson`: the
/// generator `g` writes an entry for `ty`.
#[derive(Clone)]
pub struct Site {
    pub g: String,
    pub ty: crate::ast::Type,
}

/// Runs the generator of every [`Site`] on `engine`, over
/// the types the checker gave them, and returns what they wrote.
///
/// `sites` are in source order. Each generator runs once per
/// program, over all of its types as one `TypeArg`: a run per type would write a
/// shared subtype's function twice. It runs through `linker` as an import
/// line's generator does ([`crate::loader::generation`]): its module loaded as
/// its own root, and its output cached under the `TypeArg`. With no `linker`,
/// every site fails. The output is not checked here; the caller checks the
/// program it joins. A generator's own program may call `toJson` (a `std/web/pages`
/// generator reaches it).
pub fn derive(
    program: &Program,
    sites: &[Site],
    engine: Option<&GenEngine>,
    linker: Option<crate::symbols::Linker<'_>>,
) -> Result<Derived, Diagnostic> {
    let unplaced = |e: String| Diagnostic::error(0, 0, "check", e);
    let mut out: Derived = (Vec::new(), Vec::new());
    if sites.is_empty() {
        return Ok(out);
    }
    let types = crate::types::decl_map(program);
    let mut gens: Vec<&str> = Vec::new();
    for s in sites {
        if !gens.contains(&s.g.as_str()) {
            gens.push(&s.g);
        }
    }
    for g in gens {
        let (_, name) = declared(program, g);
        let roots: Vec<crate::ast::Type> = sites
            .iter()
            .filter(|s| s.g == g)
            .map(|s| s.ty.clone())
            .collect();
        let (arg, placed, folds) =
            crate::schema_reflect::type_arg_lit(&roots, &types, g == crate::loader::VALUE_MAKERS);
        if let Some(i) = placed.iter().position(Option::is_none) {
            return Err(unplaced(format!(
                "generator `{name}` cannot reflect `{}`: it has no wire form or no source spelling",
                roots[i]
            )));
        }
        let source = answer(program, g, &arg, false, engine, linker).map_err(|f| match f {
            Unanswered::Refused(d) => *d,
            Unanswered::Failed(why) => unplaced(why),
        })?;
        let (fns, decls) = adopt(&source, (g, name), folds).map_err(unplaced)?;
        for s in sites.iter().filter(|s| s.g == g) {
            if !fns.iter().any(|f| f.name == derived_name(g, &s.ty)) {
                return Err(unplaced(format!(
                    "generator `{name}` wrote no entry for `{}`: each root node's `name` must be a function",
                    s.ty
                )));
            }
        }
        out.0.extend(fns);
        out.1.extend(decls);
    }
    Ok(out)
}

/// Why [`answer`] has none.
enum Unanswered {
    Refused(Box<Diagnostic>),
    Failed(String),
}

/// What the generator `program` links as `g` writes for the reflected literal `arg`, run as
/// [`derive`] says. With `memo`, one check of the generator serves each call
/// ([`crate::loader`]'s `checked_generator`), as a program may have a call per kernel.
fn answer(
    program: &Program,
    g: &str,
    arg: &Expr,
    memo: bool,
    engine: Option<&GenEngine>,
    linker: Option<crate::symbols::Linker<'_>>,
) -> Result<String, Unanswered> {
    written_by(program, declared(program, g), arg, memo, engine, linker)
}

/// What the `gen fn` `name` of the module `key` writes for `arg`, as [`answer`] says.
fn written_by(
    program: &Program,
    (key, name): (&str, &str),
    arg: &Expr,
    memo: bool,
    engine: Option<&GenEngine>,
    linker: Option<crate::symbols::Linker<'_>>,
) -> Result<String, Unanswered> {
    let Some((_, opts, resolver)) = linker else {
        return Err(Unanswered::Failed(format!(
            "cannot run the generator `{name}`: no load links its module"
        )));
    };
    let failed = Unanswered::Failed;
    let inner = crate::loader::generator_opts(opts, key).map_err(|r| failed(r.render()))?;
    let root = program.spellings.root.as_str();
    let refused = |ds: Vec<Diagnostic>| -> String {
        ds.into_iter()
            .take(1)
            .map(|d| match d.file {
                Some(_) => d,
                None => crate::loader::in_module(d, key, root),
            })
            .map(|d| format!("generator `{name}` does not check: {}", d.render()))
            .collect()
    };
    // The cache key holds the literal, so a change to what it reflects misses and any other
    // edit of the program hits.
    let call = crate::loader::GenCall {
        consts: &[],
        arg_repr: format!("{arg:?}"),
        reflected: std::slice::from_ref(arg),
        scope: Scope::default(),
        project: crate::loader::project_dir(opts, root).to_string(),
    };
    let gen = crate::loader::generation;
    let written = program.seen.with(|read| {
        gen(
            key,
            name,
            call,
            (true, memo),
            &inner,
            resolver,
            engine,
            (read, &mut Vec::new()),
        )
    });
    let written = written.map_err(|f| match f {
        crate::loader::GenFault::Load(ds) => failed(refused(ds)),
        crate::loader::GenFault::Reread(why) => {
            let module = crate::loader::spoken(root, key, opts);
            let rule = crate::rules::rule!(GenModuleReread, module, why);
            Unanswered::Refused(Box::new(Diagnostic::refusal(0, 0, "check", rule)))
        }
        crate::loader::GenFault::Run(GenError::Refused(ds)) => failed(refused(ds)),
        crate::loader::GenFault::Run(GenError::Failed(trap)) => failed(trap),
        crate::loader::GenFault::Run(GenError::Unchecked) => {
            failed("the engine asked to check a checked program".to_string())
        }
    })?;
    Ok(written.written.source.clone())
}

/// Why a translator of `std/generator/checked-code` answers no bytes.
#[derive(Debug, Clone)]
pub enum Untranslated {
    /// It refuses what function `at` of the code has at `line`, or as a whole if that is 0.
    Has { at: usize, line: usize, has: String },
    /// The translator `with` ended with no answer.
    Failed { with: String, why: String },
}

/// The bytes the translator `program` links as `with` makes of the `CheckedCode` of the
/// fields `code`. It runs as the generator of a `toJson` site does ([`derive`]).
///
/// # Errors
///
/// The translator's refusal, or why it did not run.
pub fn translate(
    program: &Program,
    with: &str,
    code: &[(String, Expr)],
    engine: Option<&GenEngine>,
    linker: Option<crate::symbols::Linker<'_>>,
) -> Result<Vec<u8>, Untranslated> {
    let failed = |why| Untranslated::Failed {
        with: declared(program, with).1.to_string(),
        why,
    };
    let code = Expr::StructLit {
        id: crate::ast::Id::NEW,
        alias: None,
        name: "CheckedCode".into(),
        fields: code.to_vec(),
        line: 0,
    };
    let text = answer(program, with, &code, true, engine, linker).map_err(|f| match f {
        Unanswered::Refused(d) => failed(d.render()),
        Unanswered::Failed(why) => failed(why),
    })?;
    let bad = || failed(format!("it answered `{text}`"));
    let number = |s: Option<&str>| s.and_then(|s| s.parse().ok()).ok_or_else(bad);
    if let Some(refusal) = text.strip_prefix('-') {
        let mut parts = refusal.splitn(3, ' ');
        let (at, line) = (number(parts.next())?, number(parts.next())?);
        let has = parts.next().ok_or_else(bad)?.to_string();
        return Err(Untranslated::Has { at, line, has });
    }
    let hex = text.strip_prefix('+').ok_or_else(bad)?.as_bytes();
    let digit = |b: u8| char::from(b).to_digit(16).ok_or_else(bad);
    let byte = |c: &[u8]| Ok((digit(c[0])? << 4 | digit(*c.get(1).ok_or_else(bad)?)?) as u8);
    hex.chunks(2).map(byte).collect()
}

/// What the `gen fn library` of the module `by`, a specifier written in `importer`, answers for
/// `lib`, a `ForeignLibrary` of `std/foreign`.
///
/// # Errors
///
/// Why the module did not run.
pub fn foreign_library(
    program: &Program,
    (by, importer): (&str, &str),
    lib: &Expr,
    engine: Option<&GenEngine>,
    linker: crate::symbols::Linker<'_>,
) -> Result<String, String> {
    let key = crate::loader::resolve_spec(by, importer, linker.1)?;
    (linker.2.read(&key))
        .map_err(|e| format!("`by` in {importer} names `{by}`, which cannot be read: {e}"))?;
    let to = (key.as_str(), "library");
    written_by(program, to, lib, true, engine, Some(linker)).map_err(|f| match f {
        Unanswered::Refused(d) => d.render(),
        Unanswered::Failed(why) => format!("its module `{by}`: {why}"),
    })
}

/// The module key and the declared name of the generator `program` links as
/// `g`. A declaration the loader renamed apart, or one of an injected module,
/// is in [`Program::spellings`]; any other is declared as linked, in the
/// module its function names.
fn declared<'a>(program: &'a Program, g: &'a str) -> (&'a str, &'a str) {
    if let Some((written, key)) = program.spellings.decls.get(g) {
        return (key, written);
    }
    let module = (program.functions.iter())
        .find(|f| f.name == g)
        .and_then(|f| f.module.as_deref());
    (module.unwrap_or(&program.spellings.root), g)
}

/// Parses what generator `g`, declared as `name`, wrote, `src`, and renames
/// each function and type it defines to `derive$g$<name>`. `folds` gives the
/// placeholders `src` may write ([`crate::schema_reflect::type_arg_lit`]).
fn adopt(
    src: &str,
    (g, name): (&str, &str),
    folds: HashMap<String, String>,
) -> Result<Derived, String> {
    let tokens = crate::lexer::lex(src).map_err(|d| {
        format!(
            "generator `{name}` wrote text that does not lex: {}\n{src}",
            d.message
        )
    })?;
    let (mut written, errors) = crate::parser::parse_bare(tokens);
    if let Some(d) = errors.first() {
        return Err(format!(
            "generator `{name}` wrote text that does not parse: {}\n{src}",
            d.message
        ));
    }
    let names = written.functions.iter().map(|f| f.name.as_str());
    let mut map: HashMap<String, String> = names
        .chain(written.type_decls.iter().map(|t| t.name.as_str()))
        .map(|n| (n.to_string(), format!("derive${g}${n}")))
        .collect();
    for (ph, fold) in crate::schema_reflect::PLACEHOLDERS {
        for (i, _) in src.match_indices(ph) {
            let name: String = src[i..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let real = format!("{fold}{}", &name[ph.len()..]);
            map.insert(name, real);
        }
    }
    map.extend(folds);
    // The banner a diagnostic in the written code names as its file.
    let banner = Name::from(format!("generated by {g}"));
    for f in &mut written.functions {
        f.name = map[f.name.as_str()].as_str().into();
        let last = f.params.last().map(|p| p.name.as_str());
        f.caller_line = last == Some(crate::ast::CALLER_LINE);
        f.module = Some(banner.clone());
    }
    for t in &mut written.type_decls {
        t.name = map[&t.name].clone();
        t.module = Some(banner.clone());
    }
    crate::loader::rewrite_names(&mut written, &map);
    Ok((written.functions, written.type_decls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_under_std_or_an_alias_resolves_by_its_key_and_answers_as_spelled() {
        let std = Some("/opt/vyrn/std");
        let aliased = [("ui".to_string(), "vendor/ui".to_string())];
        let allowed = ["app/ui".to_string(), "vendor/ui".to_string()];
        let scope = Scope {
            importer_dir: "app".to_string(),
            allowed: allowed.to_vec(),
            aliased: aliased.to_vec(),
            held: Vec::new(),
        };
        let none = crate::loader::MapResolver(Default::default());
        let scoped = |arg: &str| scope.key(&none, std, arg);
        let spelled = |project: &str, std: Option<&str>, arg: &str| {
            app_path(project, &aliased, std, arg, &scoped(arg).unwrap())
        };
        assert_eq!(scoped("std/kit").unwrap(), "/opt/vyrn/std/kit");
        assert_eq!(
            scoped("std/kit/Btn.vyx").unwrap(),
            "/opt/vyrn/std/kit/Btn.vyx"
        );
        for project in ["/home/me/app", "", "/opt/vyrn"] {
            assert_eq!(
                spelled(project, std, "std/kit/Btn.vyx").unwrap(),
                "std/kit/Btn.vyx"
            );
        }
        assert_eq!(spelled("", std, "ui/Btn.vyx").unwrap(), "vendor/ui/Btn.vyx");
        assert!(spelled("/home/me/app", None, "std/kit/Btn.vyx").is_err());
        assert!(scoped("std/../secret.vyrn").is_err());
        assert!(scoped("ui/../secret.vyrn").is_err());
        assert!(scoped("uikitten").is_err());
    }

    #[test]
    fn a_project_found_through_a_parent_directory_holds_its_files() {
        let of = |project: &str, key: &str| app_path(project, &[], None, key, key);
        let key = "/home/me/app/ui/Btn.vyx";
        assert_eq!(of("/home/me/app/tests/..", key).unwrap(), "ui/Btn.vyx");
        assert_eq!(of("./app/../app", "app/ui/Btn.vyx").unwrap(), "ui/Btn.vyx");
        assert!(of("/home/me/app/..x", key).is_err());
        assert!(of("/home/me/app/tests/../src", key).is_err());
    }

    /// `"."` written in a file of the working directory, or `".."` one below it, names a
    /// root with an empty key.
    #[test]
    fn the_working_directory_is_an_input_root() {
        let none = crate::loader::MapResolver(Default::default());
        let of = |dir: &str, arg: &str| {
            let scope = Scope {
                importer_dir: dir.to_string(),
                allowed: vec![String::new()],
                ..Scope::default()
            };
            scope.key(&none, None, arg)
        };
        assert_eq!(of("", "./theme.json").unwrap(), "theme.json");
        assert_eq!(of("client", "../theme.json").unwrap(), "theme.json");
        assert!(of("", "../theme.json").is_err());
        assert!(of("client", "../..").is_err());
        assert!(of("", "/etc/passwd").is_err());
    }

    /// Two builds of one size written inside the slack differ by their bytes.
    #[test]
    fn a_fresh_executable_is_named_by_its_bytes() {
        let dir = std::env::temp_dir().join(format!("vyrn-exe-id-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::write(&a, b"bldA").unwrap();
        std::fs::write(&b, b"bldB").unwrap();
        assert_ne!(executable_id(&a), executable_id(&b));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A record reads back under its own key, and any other record is a miss.
    #[test]
    fn a_damaged_foreign_or_moved_executable_record_reads_as_a_miss() {
        let hash = format!("{EXE_HASH}00ff");
        let hash = hash.as_str();
        let good = exe_record("exe-a", hash);
        assert_eq!(exe_record_hash("exe-a", &good), Some(hash));
        assert_eq!(exe_record_hash("exe-b", &good), None, "moved");
        let damaged = good.replace("00ff", "00fe");
        assert_eq!(exe_record_hash("exe-a", &damaged), None, "damaged");
        let foreign = format!("{EXE_TAG} {}\n{hash}", "0".repeat(64));
        assert_eq!(exe_record_hash("exe-a", &foreign), None, "foreign");
        let other = exe_record("exe-a", "1.0:42");
        assert_eq!(exe_record_hash("exe-a", &other), None, "not a hash");
        assert_eq!(exe_record_hash("exe-a", EXE_TAG), None, "truncated");
    }
}
