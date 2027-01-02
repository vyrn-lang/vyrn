//! The lexer: one scan of the source builds the formatter's items ([`scan`]) or
//! the parser's tokens ([`lex`]).

#[rustfmt::skip]
mod grammar;

pub(crate) use grammar::punct_tok;
pub use grammar::{Tok, CONTEXTUAL, KEYWORDS, PUNCT_SPELLINGS};

use crate::ast::Name;
use crate::diagnostics::Diagnostic;
use crate::rules::{refuse, rule, Rule};
use std::borrow::Cow;

/// An interpolation hole: its raw source and where that source starts, so the
/// nodes parsed from it carry their own lines and columns (#471).
#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    pub src: String,
    pub line: usize,
    pub col: usize,
}

impl Hole {
    /// The line and column just past the hole's closing `}`, which follows its source.
    pub fn end(&self) -> (usize, usize) {
        let mut lines = LineCol::START;
        let past = lines.of(&self.src, self.src.len());
        let (line, col) = moved(past, (self.line, self.col));
        (line, col + 1)
    }
}

thread_local! {
    // ponytail: never shrinks; an editor session keeps each name it lexed.
    static NAMES: std::cell::RefCell<std::collections::HashSet<std::sync::Arc<str>>> =
        Default::default();
}

/// The names the compiler's tables spell, which every lex shares: the contextual keywords, the
/// built-in types,
/// the builtins and their method spellings, the protocols and
/// their members, the built-in impls, the type homes, the layouts' fields and
/// the runtime calls.
fn known() -> &'static crate::hash::QuickSet<&'static str> {
    static KNOWN: std::sync::OnceLock<crate::hash::QuickSet<&'static str>> =
        std::sync::OnceLock::new();
    KNOWN.get_or_init(|| {
        use crate::prelude as p;
        let mut s = crate::hash::QuickSet::with_capacity_and_hasher(1024, Default::default());
        s.extend(grammar::CONTEXTUAL);
        s.extend(crate::spelled::names());
        s.extend((p::builtins().iter()).map(|b| b.name.trim_start_matches('@')));
        s.extend(p::METHODS.iter().map(|m| m.name));
        for pr in p::PROTOCOLS.iter() {
            s.insert(pr.name);
            s.extend(pr.assoc.iter().map(|(a, _)| a));
            s.extend(pr.members.iter().map(|m| m.name));
        }
        for (a, b) in p::BUILT_IN
            .iter()
            .chain(p::TYPE_HOMES)
            .chain(p::TYPE_HOME_FNS)
        {
            s.extend([*a, *b]);
        }
        for (n, fields, _) in p::layouts::NAMED {
            s.insert(n);
            s.extend(*fields);
        }
        s.extend(crate::loader::RUNTIME_CALLS.iter().map(|r| r.0));
        s
    })
}

/// The thread's one copy of `s`: a name costs one allocation per name a
/// thread has seen.
pub fn shared(s: &str) -> Name {
    NAMES.with(|t| {
        let mut t = t.borrow_mut();
        if let Some(n) = t.get(s) {
            return Name::from(n.clone());
        }
        let n: std::sync::Arc<str> = s.into();
        t.insert(n.clone());
        Name::from(n)
    })
}

/// An identifier's spelling. A token the parser takes moves an owned spelling
/// into a `String` of the tree and a shared one into a [`Name`]; the other
/// way costs one allocation. A name the compiler's tables hold is static and
/// becomes a [`Name`] through [`shared`]. Every other name of a module whose
/// parse skips most of its names ([`lex_imported`]) is shared.
#[derive(Debug, Clone)]
pub enum Spelling {
    Own(String),
    Shared(Name),
    Static(&'static str),
}

impl Spelling {
    pub fn as_str(&self) -> &str {
        match self {
            Spelling::Own(s) => s,
            Spelling::Shared(s) => s,
            Spelling::Static(s) => s,
        }
    }
}

impl From<&str> for Spelling {
    fn from(s: &str) -> Spelling {
        Spelling::Own(s.to_string())
    }
}

impl From<Spelling> for String {
    fn from(n: Spelling) -> String {
        match n {
            Spelling::Own(s) => s,
            Spelling::Shared(s) => s.into(),
            Spelling::Static(s) => s.to_string(),
        }
    }
}

impl From<Spelling> for Name {
    fn from(n: Spelling) -> Name {
        match n {
            Spelling::Own(s) => s.into(),
            Spelling::Shared(s) => s,
            Spelling::Static(s) => shared(s),
        }
    }
}

impl std::ops::Deref for Spelling {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for Spelling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

impl PartialEq for Spelling {
    fn eq(&self, other: &Spelling) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<str> for Spelling {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Spelling {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Spelling {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

/// A token, the 1-based line and column it starts on, and the line and column just past its
/// last character. A token no source spells ends where it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: usize,
    pub col: usize,
    pub end: (usize, usize),
}

/// Drops a `vyrn"""` quote's closing indentation, Swift's rule: when the text
/// opens with a newline and its last line holds only whitespace, that
/// whitespace leaves the start of every line, and the opening newline and the
/// last line with the newline before it go. A part that starts after a hole
/// starts mid-line, so only text after a newline is a line start.
fn dedent(parts: &mut [String]) {
    let Some(last) = parts.last() else { return };
    let Some(nl) = last.rfind('\n') else { return };
    let close = last[nl + 1..].to_string();
    let opens = parts.first().is_some_and(|p| p.starts_with('\n'));
    if opens && close.trim().is_empty() {
        let n = parts.len();
        parts[n - 1].truncate(nl);
        for (i, part) in parts.iter_mut().enumerate() {
            let mut out = String::with_capacity(part.len());
            for (j, line) in part.split_inclusive('\n').enumerate() {
                let start = j > 0 || i == 0;
                out.push_str(match start {
                    true => line.strip_prefix(close.as_str()).unwrap_or(line),
                    false => line,
                });
            }
            *part = out;
        }
        if let Some(first) = parts.first_mut() {
            if first.starts_with('\n') {
                first.remove(0);
            }
        }
    }
}

/// Returns the `(kind, text)` pair the `lex()` builtin gives generators: `kind` is
/// a stable category name, `text` a literal's decoded value or the spelling.
pub fn token_name_and_text(tok: &Tok) -> (&'static str, String) {
    match tok {
        Tok::Int(n) => ("int", n.to_string()),
        // A byte literal reads as its integer value.
        Tok::Byte(n) => ("int", n.to_string()),
        Tok::Float(f) => ("float", format!("{f:?}")),
        Tok::Str(s) => ("string", s.clone()),
        Tok::TemplateStr { parts, .. } => ("template", parts.join("")),
        Tok::Doc(s) => ("doc", s.clone()),
        Tok::Ident(s) => ("ident", s.to_string()),
        Tok::Eof => ("eof", String::new()),
        t => match t.keyword_text() {
            Some(w) => ("keyword", w.to_string()),
            None => (
                "punct",
                t.punct_text()
                    .expect("every token that is not a literal, a keyword or `Eof` is punctuation")
                    .to_string(),
            ),
        },
    }
}

/// Returns how `tok` reads in a refusal: its spelling, a literal written back as
/// source with its escapes.
pub fn spelling(tok: &Tok) -> String {
    match tok {
        Tok::Str(s) => crate::gen::escape_string_literal(s),
        Tok::TemplateStr { parts, exprs } => {
            let mut out = String::from("\"");
            for (i, part) in parts.iter().enumerate() {
                let quoted = crate::gen::escape_string_literal(part);
                out.push_str(&quoted[1..quoted.len() - 1]);
                if let Some(hole) = exprs.get(i) {
                    out.push_str("\\{");
                    out.push_str(&hole.src);
                    out.push('}');
                }
            }
            out.push('"');
            out
        }
        Tok::Byte(b) => format!("'{}'", char::from(*b).escape_default()),
        Tok::Doc(s) => format!("/// {s}"),
        t => token_name_and_text(t).1,
    }
}

/// One lexical item, a token or a comment, with the span of its raw source
/// text and the lines it spans. [`lex`] drops the comments and keeps the
/// payloads. The formatter keeps the comments and prints the raw text
/// ([`Triv::text`]), changing only the whitespace between items, so it never
/// re-escapes a literal.
#[derive(Debug, Clone)]
pub struct Triv {
    pub kind: TrivKind,
    /// The raw source text, as a byte range of the scanned source
    /// ([`Triv::text`]). A comment keeps its slashes; its trailing whitespace
    /// and CR fall outside the range.
    pub span: std::ops::Range<usize>,
    /// 1-based line the item starts on.
    pub start_line: usize,
    /// 1-based start column. The formatter never reads it: it re-indents everything.
    pub col: usize,
    /// 1-based end line; it differs from `start_line` only for a multi-line string.
    pub end_line: usize,
    /// 1-based column on `end_line` just past the item's last character.
    pub end_col: usize,
    /// Whether whitespace, a newline or a comment precedes this item. It tells a
    /// generic `<`/`>`, which is tight, from a comparison.
    pub space_before: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TrivKind {
    /// A token with its payload. The formatter reads only its kind and prints the
    /// raw text.
    Tok(Tok),
    /// A `//` line comment, `////+` included.
    Comment,
    /// A `///` doc line. The payload is the markdown [`lex`] attaches to the next
    /// declaration: the line minus `///`, a trailing CR and one leading space.
    Doc(String),
}

impl Triv {
    /// The raw source text of the item in `src`, the source [`scan`] read.
    pub fn text<'s>(&self, src: &'s str) -> &'s str {
        &src[self.span.clone()]
    }
}

/// One scan of a source file: every item in order, and the end position where
/// [`lex`] puts `Eof`.
pub struct Scan<I = Triv> {
    pub items: Vec<I>,
    pub end_line: usize,
    pub end_col: usize,
}

/// Scans `src` once into every lexical item and the end position.
///
/// The rules are `vyrn.syntax`'s, as [`grammar`] states them; this module builds
/// the items and decodes each literal's value. [`lex`] runs the same scan and
/// hooks, so `vyrn fmt` formats only files `vyrn check` lexes. A literal's
/// payload is decoded here and its raw text kept beside it, so the formatter
/// scans once.
pub fn scan(src: &str) -> Result<Scan, Diagnostic> {
    scan_as(src, false, false, Vec::new())
}

/// [`scan`] with `quote` saying whether `src` is a code quote's text, where a NUL is
/// a hole, its items appended to `items`.
fn scan_as<I: Item>(
    src: &str,
    quote: bool,
    shared: bool,
    items: Vec<I>,
) -> Result<Scan<I>, Diagnostic> {
    let mut items = scan_items::<I>(src, quote, shared, None, items)?;
    let (end_line, end_col) = items.lines.of(src, src.len());
    Ok(Scan {
        items: items.items,
        end_line,
        end_col,
    })
}

/// The hooks after one scan of `src`, its items appended to `items`; `maps`
/// is `Some` to keep each plain string literal's [`LiteralMap`].
fn scan_items<I: Item>(
    src: &str,
    quote: bool,
    shared: bool,
    maps: Option<Vec<LiteralMap>>,
    items: Vec<I>,
) -> Result<Items<'_, I>, Diagnostic> {
    let items = Items {
        src,
        quote,
        shared,
        items,
        escapes: Vec::new(),
        maps,
        lines: LineCol::START,
        start: 0,
        end: 0,
    };
    let mut scanner = grammar::Scanner::new(src, items);
    scanner.scan().map_err(|d| *d)?;
    Ok(scanner.hooks)
}

/// Where the decoded text of one string literal with no hole sits in its
/// source: the literal's line and column, and the byte offsets at which
/// decoded and source text realign after each escape and each CRLF.
#[derive(Debug, Clone, PartialEq)]
pub struct LiteralMap {
    pub line: usize,
    pub col: usize,
    /// The source offset of the first byte after the opening quote.
    body: usize,
    /// `(decoded, source)` pairs in increasing order; empty where decoded and
    /// source bytes agree one for one.
    breaks: Vec<(usize, usize)>,
}

impl LiteralMap {
    /// Returns the source byte offset of decoded byte `decoded`. A byte an
    /// escape decodes to maps into the escape.
    pub fn source(&self, decoded: usize) -> usize {
        let at = self.breaks.partition_point(|&(d, _)| d <= decoded);
        match at {
            0 => self.body + decoded,
            i => self.breaks[i - 1].1 + (decoded - self.breaks[i - 1].0),
        }
    }
}

/// Returns the [`LiteralMap`] of each string literal of `src` with no hole, in
/// source order. Only an island's check and its colours call it; [`lex`]
/// builds no map.
pub fn literal_maps(src: &str) -> Result<Vec<LiteralMap>, Diagnostic> {
    let items = scan_items::<Token>(src, false, false, Some(Vec::new()), Vec::new())?;
    Ok(items.maps.unwrap_or_default())
}

/// Returns the 1-based line and character column of byte `offset` of `src`,
/// a character boundary.
pub fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let mut lines = LineCol::START;
    lines.of(src, offset)
}

/// Returns the byte offset of 1-based `line` and character column `col` of `src`,
/// the inverse of [`line_col`]; the end of the line where the column is past it.
pub(crate) fn offset_of(src: &str, line: usize, col: usize) -> usize {
    let mut lines = src.split_inclusive('\n');
    let start: usize = lines.by_ref().take(line - 1).map(str::len).sum();
    let text = lines.next().unwrap_or("");
    let at = text.char_indices().nth(col - 1);
    start + at.map_or(text.len(), |(i, _)| i)
}

/// The 1-based line and character column of a byte offset, counted on from
/// the offset asked before.
#[derive(Clone, Copy)]
struct LineCol {
    at: usize,
    line: usize,
    col: usize,
}

impl LineCol {
    const START: LineCol = LineCol {
        at: 0,
        line: 1,
        col: 1,
    };

    /// Returns the line and column of byte `to` of `src`, a character boundary.
    /// An offset before the last one asked recounts from the start.
    fn of(&mut self, src: &str, to: usize) -> (usize, usize) {
        if to < self.at {
            *self = LineCol::START;
        }
        // A character starts at every byte but a UTF-8 continuation byte.
        let chars = |b: &[u8]| b.iter().filter(|&&b| b & 0xC0 != 0x80).count();
        let seg = &src.as_bytes()[self.at..to];
        // Most segments are a blank and a token: ASCII on one line.
        if seg.iter().all(|&b| b != b'\n' && b < 0x80) {
            self.col += seg.len();
        } else if let Some(nl) = seg.iter().rposition(|&b| b == b'\n') {
            self.line += seg[..=nl].iter().filter(|&&b| b == b'\n').count();
            self.col = 1 + chars(&seg[nl + 1..]);
        } else {
            self.col += chars(seg);
        }
        self.at = to;
        (self.line, self.col)
    }
}

/// What an escape of a string literal decodes to.
enum Escape {
    Char(char),
    /// A `\{ expr }` hole.
    Hole,
}

/// What a scan keeps of each item: the formatter's [`Triv`], or the parser's
/// [`Token`], which drops a comment. One scan builds either, so [`lex`] copies
/// no item.
trait Item: Sized {
    /// The item `kind` makes, starting at `at`, its last character before `stop`, and printed
    /// as `span`; `None` where this output keeps no such item.
    fn of(
        kind: TrivKind,
        at: (usize, usize),
        stop: (usize, usize),
        span: std::ops::Range<usize>,
        space_before: bool,
    ) -> Option<Self>;
    /// The item's token where it is an identifier or a keyword, which lies on
    /// one line, and that line.
    fn word(&self) -> Option<(&Tok, usize)>;
    /// Makes the item the identifier `text`, which a splice grew to end at byte `end`, the
    /// line and column `stop`.
    fn grow(&mut self, text: &str, end: usize, stop: (usize, usize));
}

impl Tok {
    /// Whether it is an identifier or a reserved word, each of which names a field.
    #[inline]
    pub(crate) fn is_word(&self) -> bool {
        matches!(self, Tok::Ident(_)) || self.keyword_text().is_some()
    }
}

impl Item for Triv {
    fn of(
        kind: TrivKind,
        (start_line, col): (usize, usize),
        (end_line, end_col): (usize, usize),
        span: std::ops::Range<usize>,
        space_before: bool,
    ) -> Option<Self> {
        Some(Triv {
            kind,
            span,
            start_line,
            col,
            end_line,
            end_col,
            space_before,
        })
    }

    fn word(&self) -> Option<(&Tok, usize)> {
        match &self.kind {
            TrivKind::Tok(t) if t.is_word() => Some((t, self.start_line)),
            _ => None,
        }
    }

    fn grow(&mut self, text: &str, end: usize, stop: (usize, usize)) {
        self.span.end = end;
        self.end_col = stop.1;
        self.kind = TrivKind::Tok(Tok::Ident(text.into()));
    }
}

impl Item for Token {
    fn of(
        kind: TrivKind,
        (line, col): (usize, usize),
        end: (usize, usize),
        _: std::ops::Range<usize>,
        _: bool,
    ) -> Option<Self> {
        let tok = match kind {
            TrivKind::Comment => return None,
            TrivKind::Doc(text) => Tok::Doc(text),
            TrivKind::Tok(t) => t,
        };
        Some(Token {
            tok,
            line,
            col,
            end,
        })
    }

    fn word(&self) -> Option<(&Tok, usize)> {
        self.tok.is_word().then_some((&self.tok, self.line))
    }

    fn grow(&mut self, text: &str, _: usize, stop: (usize, usize)) {
        self.end = stop;
        self.tok = Tok::Ident(text.into());
    }
}

/// The items of one scan, built as the scanner reports its rules.
struct Items<'s, I> {
    src: &'s str,
    /// Whether the source is a code quote's text.
    quote: bool,
    /// Whether every word's name is [`shared`].
    shared: bool,
    items: Vec<I>,
    /// The escapes of the string literal being scanned, each with its byte
    /// range from the backslash; the `string` hook empties it.
    escapes: Vec<(std::ops::Range<usize>, Escape)>,
    /// Each plain string literal's map, kept only by [`literal_maps`].
    maps: Option<Vec<LiteralMap>>,
    lines: LineCol,
    /// The start of the last item, kept or not, for a splice to grow it.
    start: usize,
    /// The end of the last item, so the next knows whether space precedes it.
    end: usize,
}

impl<I: Item> Items<'_, I> {
    /// Pushes an item that starts at `at`, a line and column. `span` is its printed text, and
    /// its rule matched up to `end`.
    fn push(
        &mut self,
        kind: TrivKind,
        at: (usize, usize),
        span: std::ops::Range<usize>,
        end: usize,
    ) {
        let space_before = self.items.is_empty() || self.end < span.start;
        self.start = span.start;
        let stop = self.lines.of(self.src, span.end);
        self.items.extend(I::of(kind, at, stop, span, space_before));
        self.end = end;
    }

    /// Pushes a line comment or doc line; its printed text drops trailing
    /// blanks and the CR of a CRLF line.
    fn push_line(&mut self, kind: TrivKind, start: usize, end: usize) {
        let at = self.lines.of(self.src, start);
        let text = self.src[start..end].trim_end_matches(['\r', ' ', '\t']);
        self.push(kind, at, start..start + text.len(), end);
    }
}

impl<I: Item> grammar::Hooks for Items<'_, I> {
    fn refuse(&mut self, at: usize, rule: Rule) -> Box<Diagnostic> {
        let (line, col) = self.lines.of(self.src, at);
        Box::new(Diagnostic::refusal(line, col, "lex", rule))
    }

    fn punct(&mut self, start: usize, end: usize, tok: Tok) -> Result<(), Box<Diagnostic>> {
        let at = self.lines.of(self.src, start);
        self.push(TrivKind::Tok(tok), at, start..end, end);
        Ok(())
    }

    fn comment(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        self.push_line(TrivKind::Comment, start, end);
        Ok(())
    }

    fn doc(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        // A CRLF file leaves a trailing `\r`; strip it so it never reaches markdown.
        let text = &self.src[start + 3..end];
        let text = text.strip_suffix('\r').unwrap_or(text);
        let text = text.strip_prefix(' ').unwrap_or(text).to_string();
        self.push_line(TrivKind::Doc(text), start, end);
        Ok(())
    }

    fn word(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        let at = self.lines.of(self.src, start);
        let text = &self.src[start..end];
        let name = || match (known().get(text), self.shared) {
            (Some(s), _) => Spelling::Static(s),
            (None, true) => Spelling::Shared(shared(text)),
            (None, false) => text.into(),
        };
        let tok = grammar::keyword(text).unwrap_or_else(|| Tok::Ident(name()));
        self.push(TrivKind::Tok(tok), at, start..end, end);
        Ok(())
    }

    fn splice(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        if !self.quote {
            return Err(self.refuse(start, rule!(UnexpectedChar, c = "'\\0'")));
        }
        let src = self.src;
        // A comment runs to the end of its line, so a splice that touches the
        // last item touches a kept one.
        match self.items.last_mut() {
            Some(last) if self.end == start && last.word().is_some() => {
                let stop = self.lines.of(src, end);
                last.grow(&src[self.start..end], end, stop);
                self.end = end;
            }
            _ => {
                let at = self.lines.of(src, start);
                let tok = TrivKind::Tok(Tok::Ident(src[start..end].into()));
                self.push(tok, at, start..end, end);
            }
        }
        Ok(())
    }

    fn number(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        let at = self.lines.of(self.src, start);
        let text = &self.src[start..end];
        // `t.0.1` reads a part of a part, so digits right after a `.` are no float.
        let before = self.src[..start].strip_suffix('.');
        if let (Some((whole, _)), Some(b)) = (text.split_once('.'), before) {
            if !b.ends_with('.') && text.bytes().all(|c| c == b'.' || c.is_ascii_digit()) {
                let dot = start + whole.len();
                self.number(start, dot)?;
                let at = self.lines.of(self.src, dot);
                self.push(TrivKind::Tok(Tok::Dot), at, dot..dot + 1, dot + 1);
                return self.number(dot + 1, end);
            }
        }
        let digits = match text.contains('_') {
            true => Cow::Owned(text.replace('_', "")),
            false => Cow::Borrowed(text),
        };
        let decimal = !matches!(digits.as_bytes(), [b'0', b'x', ..]);
        let tok = if decimal && digits.contains(['.', 'e', 'E']) {
            // Every such text is in f64::from_str's grammar, which rounds one too large
            // to infinity, so the parse never fails.
            Tok::Float(digits.parse().expect("the grammar's float parses as f64"))
        } else {
            let value = match digits.as_bytes() {
                [b'0', b'x', ..] => u64::from_str_radix(&digits[2..], 16),
                [b'0', b'b', ..] => u64::from_str_radix(&digits[2..], 2),
                _ => digits.parse(),
            };
            // A literal above `i64::MAX`, reachable only for `UInt64`, keeps its `u64` bit
            // pattern.
            Tok::Int(value.map_err(|_| refuse!("lex", at.0, at.1, IntOutOfRange, text))? as i64)
        };
        self.push(TrivKind::Tok(tok), at, start..end, end);
        Ok(())
    }

    fn byte(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        let at = self.lines.of(self.src, start);
        let value = match &self.src.as_bytes()[start + 1..end - 1] {
            [b'\\', b'n'] => Some(b'\n'),
            [b'\\', b't'] => Some(b'\t'),
            [b'\\', b'r'] => Some(b'\r'),
            [b'\\', b'0'] => Some(0),
            [b'\\', b'x', ..] => u8::from_str_radix(&self.src[start + 3..end - 1], 16).ok(),
            [b'\\', c @ (b'\\' | b'\'')] | [c] => Some(*c),
            _ => None,
        };
        let value = value.expect("vyrn.syntax's byteBody admits one byte or one escape");
        self.push(TrivKind::Tok(Tok::Byte(value)), at, start..end, end);
        Ok(())
    }

    /// A raw NUL in a code quote's text is a hole (`parser::skeleton_refusal`
    /// writes the quote's own NULs as `\u{0}`), and a hole cannot stand in a
    /// string literal of the text.
    fn str_item(&mut self, start: usize, _end: usize, q: usize) -> Result<(), Box<Diagnostic>> {
        if self.quote && self.src.as_bytes()[start] == 0 {
            return Err(self.refuse(q, Rule::SkeletonUnparsable {}));
        }
        Ok(())
    }

    /// An escape after its backslash, at `start`; `q` is its string's opening quote.
    fn esc(&mut self, start: usize, end: usize, q: usize) -> Result<(), Box<Diagnostic>> {
        let src = self.src;
        let value = match src.as_bytes()[start] {
            b'n' => Escape::Char('\n'),
            b't' => Escape::Char('\t'),
            b'r' => Escape::Char('\r'),
            c @ (b'\\' | b'"') => Escape::Char(c as char),
            b'{' => Escape::Hole,
            // `\u{XXXX}`: a Unicode scalar by hex code point.
            b'u' => {
                let hex = src[start + 2..end - 1].trim();
                let c = u32::from_str_radix(hex, 16)
                    .map_err(|_| self.refuse(q, Rule::UnicodeEscapeDigits {}))?;
                let c = char::from_u32(c)
                    .ok_or_else(|| self.refuse(q, Rule::UnicodeEscapeScalar {}))?;
                Escape::Char(c)
            }
            other => unreachable!("vyrn.syntax's esc rule admits no {:?}", other as char),
        };
        self.escapes.push((start - 1..end, value));
        Ok(())
    }

    fn string(&mut self, start: usize, end: usize) -> Result<(), Box<Diagnostic>> {
        let src = self.src;
        let at = self.lines.of(src, start);
        // In a `"""` string a lone `"` or `""` is text; only the delimiters differ.
        let quotes = if src[start..].starts_with("\"\"\"") {
            3
        } else {
            1
        };
        let mut escapes = std::mem::take(&mut self.escapes);
        let mut parts: Vec<String> = Vec::new();
        let mut exprs: Vec<Hole> = Vec::new();
        let mut cur = String::new();
        let mut from = start + quotes;
        let mut breaks = self.maps.as_ref().map(|_| Vec::new());
        for (range, value) in escapes.drain(..) {
            push_text(&mut cur, &src[from..range.start], from, breaks.as_mut());
            match value {
                Escape::Char(c) => {
                    cur.push(c);
                    if let Some(b) = &mut breaks {
                        b.push((cur.len(), range.end));
                    }
                }
                Escape::Hole => {
                    parts.push(std::mem::take(&mut cur));
                    let inner = range.start + 2..range.end - 1;
                    let (line, col) = self.lines.of(src, inner.start);
                    exprs.push(Hole {
                        src: src[inner].to_string(),
                        line,
                        col,
                    });
                }
            }
            from = range.end;
        }
        self.escapes = escapes;
        push_text(&mut cur, &src[from..end - quotes], from, breaks.as_mut());
        // A `vyrn"""` code quote, its tag the item before it on its line as the
        // parser reads it, drops its closing indentation. Only here are the raw
        // delimiters known: `vyrn"\n"` is no multi-line quote.
        let quote = quotes == 3
            && (self.items.last().and_then(I::word))
                .is_some_and(|(t, line)| line == at.0 && matches!(t, Tok::Ident(n) if n == "vyrn"));
        let tok = if exprs.is_empty() {
            if quote {
                dedent(std::slice::from_mut(&mut cur));
            }
            if let (Some(maps), Some(breaks), false) = (&mut self.maps, breaks, quote) {
                let (line, col) = at;
                let body = start + quotes;
                maps.push(LiteralMap {
                    line,
                    col,
                    body,
                    breaks,
                });
            }
            Tok::Str(cur)
        } else {
            parts.push(cur); // the trailing fragment after the last hole
            if quote {
                dedent(&mut parts);
            }
            Tok::TemplateStr { parts, exprs }
        };
        // The token sits at the opening quote, so a diagnostic on a multi-line
        // string points where it starts. Only a string spans lines.
        self.push(TrivKind::Tok(tok), at, start..end, end);
        Ok(())
    }
}

/// Appends the raw text of a string literal with each CRLF as LF, so a
/// multi-line string has the same bytes on every checkout. The raw text keeps
/// the CR for the formatter. `at` is the raw text's source offset; `breaks`,
/// where given, gains a [`LiteralMap`] pair after each CRLF.
fn push_text(
    cur: &mut String,
    raw: &str,
    mut at: usize,
    mut breaks: Option<&mut Vec<(usize, usize)>>,
) {
    let mut lines = raw.split("\r\n");
    if let Some(first) = lines.next() {
        cur.push_str(first);
        at += first.len();
    }
    for line in lines {
        cur.push('\n');
        at += 2;
        if let Some(b) = breaks.as_deref_mut() {
            b.push((cur.len(), at));
        }
        cur.push_str(line);
        at += line.len();
    }
}

/// Returns every item [`scan`] finds, comments included, for the formatter.
pub fn lex_with_trivia(src: &str) -> Result<Vec<Triv>, Diagnostic> {
    Ok(scan(src)?.items)
}

/// Tokenizes `src`: [`scan`]'s items without comments, closed by `Eof`. Returns
/// an error diagnostic for the first malformed token.
pub fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    Ok(with_eof(scan_as(src, false, false, Vec::new())?))
}

/// [`lex`] for a module whose parse takes few of its names: an imported one,
/// whose tests it skips, or one only searched. Its names are shared.
pub fn lex_imported(src: &str) -> Result<Vec<Token>, Diagnostic> {
    Ok(with_eof(scan_as(src, false, true, Vec::new())?))
}

/// Appends to `out` the [`lex`] of `src`, a piece of a file that starts at
/// `at`, a line and column: each token and the refusal carry their place in
/// the file. Its names are shared where `shared` is true.
pub fn lex_at(
    src: &str,
    at: (usize, usize),
    shared: bool,
    out: &mut Vec<Token>,
) -> Result<(), Diagnostic> {
    let from = out.len();
    let scanned = scan_as(src, false, shared, std::mem::take(out)).map_err(|mut d| {
        (d.line, d.col) = moved((d.line, d.col), at);
        d
    })?;
    *out = with_eof(scanned);
    for t in &mut out[from..] {
        (t.line, t.col) = moved((t.line, t.col), at);
        t.end = moved(t.end, at);
    }
    Ok(())
}

/// Where a place of a piece's own lexing lies in the file, when the piece
/// starts at `from` there.
pub(crate) fn moved((line, col): (usize, usize), from: (usize, usize)) -> (usize, usize) {
    match line {
        1 => (from.0, col + from.1 - 1),
        _ => (line + from.0 - 1, col),
    }
}

/// Tokenizes a code quote's text, each NUL a hole: a word, alone or part of a longer
/// one. Only [`crate::parser::skeleton_refusal`] and the holes of the text it reads
/// come here, and no part holds a NUL, because no string does.
pub(crate) fn lex_quote(src: &str) -> Result<Vec<Token>, Diagnostic> {
    Ok(with_eof(scan_as(src, true, false, Vec::new())?))
}

/// The tokens of a [`scan`], comments dropped and `Eof` last, for a reader
/// that also reads the items' spans.
pub fn tokens(scanned: Scan) -> Vec<Token> {
    let mut items = Vec::with_capacity(scanned.items.len() + 1);
    items.extend((scanned.items.into_iter()).filter_map(|t| {
        Token::of(
            t.kind,
            (t.start_line, t.col),
            (t.end_line, t.end_col),
            t.span,
            false,
        )
    }));
    let (end_line, end_col) = (scanned.end_line, scanned.end_col);
    with_eof(Scan {
        items,
        end_line,
        end_col,
    })
}

/// The tokens of `scanned` closed by `Eof`.
fn with_eof(scanned: Scan<Token>) -> Vec<Token> {
    let mut out = scanned.items;
    out.push(Token {
        tok: Tok::Eof,
        line: scanned.end_line,
        col: scanned.end_col,
        end: (scanned.end_line, scanned.end_col),
    });
    out
}

#[cfg(test)]
mod tests {
    /// The source text each decoded byte of the one literal of `src` maps to.
    fn mapped(src: &str) -> String {
        let maps = literal_maps(src).unwrap();
        let [m] = &maps[..] else {
            panic!("one literal")
        };
        let Tok::Str(text) = &lex(src).unwrap()[0].tok else {
            panic!("a string")
        };
        (0..text.len())
            .map(|d| &src[m.source(d)..m.source(d) + 1])
            .collect()
    }

    #[test]
    fn an_imported_name_the_tables_hold_is_the_tables_own() {
        let toks = lex_imported("swapRemove payloadOf payloadOf").unwrap();
        assert!(matches!(
            &toks[0].tok,
            Tok::Ident(Spelling::Static("swapRemove"))
        ));
        let (Tok::Ident(Spelling::Shared(a)), Tok::Ident(Spelling::Shared(b))) =
            (&toks[1].tok, &toks[2].tok)
        else {
            panic!("two shared names")
        };
        assert!(std::ptr::eq(a.as_str(), b.as_str()));
    }

    #[test]
    fn a_literal_with_no_escape_maps_one_for_one() {
        assert_eq!(mapped("\"pay rent\""), "pay rent");
        assert!(literal_maps("\"ab\"").unwrap()[0].breaks.is_empty());
    }

    #[test]
    fn a_literal_maps_past_an_escape() {
        assert_eq!(mapped(r#""a\tb\\c""#), r"a\b\c");
    }

    #[test]
    fn a_literal_maps_past_a_unicode_escape() {
        let src = r#""x\u{e9}y""#;
        let m = &literal_maps(src).unwrap()[0];
        assert_eq!((m.source(0), m.source(3)), (1, 8));
    }

    #[test]
    fn a_literal_maps_past_a_crlf() {
        assert_eq!(mapped("\"a\r\nb\""), "a\rb");
        let m = &literal_maps("\"a\r\nb\"").unwrap()[0];
        assert_eq!(m.source(2), 4);
    }

    #[test]
    fn a_literal_with_a_hole_has_no_map() {
        assert!(literal_maps(r#""a\{x}b" "c""#).unwrap().len() == 1);
    }

    use super::*;

    #[test]
    fn a_nul_is_a_hole_only_in_a_quote() {
        for src in ["\0", "a\0", "\0a", "fn \0"] {
            let err = lex(src).err().expect("refused");
            assert_eq!(err.message, "unexpected character '\\0'", "{src:?}");
            let word = lex_quote(src).expect("reads");
            assert!(word
                .iter()
                .any(|t| matches!(&t.tok, Tok::Ident(w) if w.contains('\0'))));
        }
    }

    /// A string literal's error sits where the literal starts, as its token does:
    /// the line it reports holds the column it reports.
    #[test]
    fn a_string_error_points_at_the_opening_quote() {
        for (src, why) in [
            ("  \"\n", "unterminated"),
            ("  \"a\nb\\q\"", "unknown escape"),
            ("  \"a\nb\\{\"", "unterminated interpolation"),
        ] {
            let d = scan(src)
                .err()
                .unwrap_or_else(|| panic!("{why}: {src:?} lexes"));
            assert_eq!((d.line, d.col), (1, 3), "{why}: {src:?}");
        }
    }

    #[test]
    fn a_number_reads_in_each_radix_with_separated_digits() {
        for (src, want) in [
            ("1_000", 1000),
            ("0xFf", 255),
            ("0b1010_0101", 165),
            ("0xffff_ffff_ffff_ffff", -1),
        ] {
            assert_eq!(lex(src).unwrap()[0].tok, Tok::Int(want), "{src}");
        }
        for (src, want) in [("1_0.2_5", 10.25), ("1.5e-3", 0.0015), ("2E+1_0", 2e10)] {
            assert_eq!(lex(src).unwrap()[0].tok, Tok::Float(want), "{src}");
        }
        assert_eq!(lex("0x1e5").unwrap()[0].tok, Tok::Int(0x1e5));
    }

    #[test]
    fn a_number_that_runs_into_a_word_is_refused_at_its_start() {
        for src in [
            "0x", "0xg", "0b", "0b12", "1_", "1__0", "1.5_", "1e", "1e+", "1.0e5x", "0X1F",
        ] {
            let d = lex(src).err().unwrap_or_else(|| panic!("{src} lexes"));
            assert!(d.message.contains("a number is"), "{src}: {}", d.message);
            assert_eq!((d.line, d.col), (1, 1), "{src}");
        }
    }

    #[test]
    fn lexes_operators_and_keywords() {
        let toks = lex("fn main() -> Int64 { let x = 1 + 2; }").unwrap();
        let kinds: Vec<Tok> = toks.into_iter().map(|t| t.tok).collect();
        assert_eq!(
            kinds,
            vec![
                Tok::Fn,
                Tok::Ident("main".into()),
                Tok::LParen,
                Tok::RParen,
                Tok::Arrow,
                Tok::Ident("Int64".into()),
                Tok::LBrace,
                Tok::Let,
                Tok::Ident("x".into()),
                Tok::Eq,
                Tok::Int(1),
                Tok::Plus,
                Tok::Int(2),
                Tok::Semi,
                Tok::RBrace,
                Tok::Eof,
            ]
        );
    }

    #[test]
    fn lexes_bitwise_and_shift_tokens() {
        // `<<` and `>>` are greedy; the type parser splits a `>>`.
        let kinds: Vec<Tok> = lex("a & b | c ^ ~d << e >> f")
            .unwrap()
            .into_iter()
            .map(|t| t.tok)
            .collect();
        assert_eq!(
            kinds,
            vec![
                Tok::Ident("a".into()),
                Tok::Amp,
                Tok::Ident("b".into()),
                Tok::Pipe,
                Tok::Ident("c".into()),
                Tok::Caret,
                Tok::Tilde,
                Tok::Ident("d".into()),
                Tok::Shl,
                Tok::Ident("e".into()),
                Tok::Shr,
                Tok::Ident("f".into()),
                Tok::Eof,
            ]
        );
    }

    #[test]
    fn tracks_lines_and_skips_comments() {
        let toks = lex("// c\nlet\n  x").unwrap();
        assert_eq!(toks[0].tok, Tok::Let);
        assert_eq!(toks[0].line, 2);
        assert_eq!(toks[1].line, 3);
    }

    #[test]
    fn multiline_string_token_is_anchored_at_its_start() {
        let toks = lex("let\n\"a\nb\nc\"\nx").unwrap();
        assert!(matches!(toks[1].tok, Tok::Str(_)));
        assert_eq!(toks[1].line, 2, "anchored at the opening quote");
        assert_eq!(toks[2].line, 5, "counting still advances past it");
    }

    #[test]
    fn doc_comment_strips_trailing_cr() {
        let toks = lex("/// hello\r\nfn").unwrap();
        assert_eq!(toks[0].tok, Tok::Doc("hello".into()));
    }

    #[test]
    fn hole_scanner_skips_comments_and_char_literals() {
        let toks = lex("\"\\{'}'}\"").unwrap();
        assert!(
            matches!(&toks[0].tok, Tok::TemplateStr { exprs, .. } if exprs[0].src == "'}'"),
            "{:?}",
            toks[0].tok
        );
        let toks = lex("\"\\{ 1 + // } not the end\n 2 }\"").unwrap();
        assert!(
            matches!(&toks[0].tok, Tok::TemplateStr { exprs, .. } if exprs[0].src.contains("2")),
            "{:?}",
            toks[0].tok
        );
    }

    #[test]
    fn hole_nested_string_newlines_keep_line_counting_current() {
        let toks = lex("let\n\"\\{ \"x\ny\" }\"\nlet").unwrap();
        assert_eq!(toks[2].line, 4, "counting resumes correctly after the hole");
        assert_eq!(toks.last().unwrap().line, 4);
    }

    #[test]
    fn raw_newline_in_byte_literal_is_rejected() {
        let e = lex("'\n'").unwrap_err();
        assert!(e.message.contains("raw newline"), "{}", e.message);
    }

    // Byte literals.

    fn byte_of(src: &str) -> u8 {
        match lex(src).unwrap()[0].tok {
            Tok::Byte(b) => b,
            ref other => panic!("expected a byte literal, got {other:?}"),
        }
    }

    #[test]
    fn byte_literal_printable_ascii_and_escapes() {
        assert_eq!(byte_of("'a'"), 97);
        assert_eq!(byte_of("'{'"), 123);
        assert_eq!(byte_of("'0'"), 48);
        assert_eq!(byte_of("' '"), 32); // space is printable ASCII
        assert_eq!(byte_of("'~'"), 126); // top of the printable range
        assert_eq!(byte_of("'\\n'"), 0x0A);
        assert_eq!(byte_of("'\\t'"), 0x09);
        assert_eq!(byte_of("'\\r'"), 0x0D);
        assert_eq!(byte_of("'\\0'"), 0x00);
        assert_eq!(byte_of("'\\''"), 0x27);
        assert_eq!(byte_of("'\\\\'"), 0x5C);
        assert_eq!(byte_of("'\\x41'"), 0x41);
        assert_eq!(byte_of("'\\xff'"), 0xFF);
        assert_eq!(byte_of("'\\x00'"), 0x00);
    }

    #[test]
    fn byte_literal_error_cases_have_pinned_wording() {
        assert!(lex("''")
            .unwrap_err()
            .message
            .contains("empty byte literal"));
        let e = lex("'ab'").unwrap_err();
        assert!(
            e.message.contains("single-quoted strings are not allowed"),
            "{}",
            e.message
        );
        let e = lex("'\u{e9}'").unwrap_err();
        assert!(
            e.message.contains(
                "byte literal must be a single ASCII byte; write the UTF-8 bytes explicitly"
            ),
            "{}",
            e.message
        );
        assert!(lex("'a")
            .unwrap_err()
            .message
            .contains("unterminated byte literal"));
        assert!(lex("'")
            .unwrap_err()
            .message
            .contains("unterminated byte literal"));
        assert!(lex("'\\u{41}'")
            .unwrap_err()
            .message
            .contains("unknown byte escape"));
        assert!(lex("'\\xzz'")
            .unwrap_err()
            .message
            .contains("two hex digits"));
    }

    #[test]
    fn quote_inside_string_and_template_stays_plain_text() {
        assert_eq!(lex("\"it's\"").unwrap()[0].tok, Tok::Str("it's".into()));
        assert_eq!(
            lex("\"\"\"a'b\"\"\"").unwrap()[0].tok,
            Tok::Str("a'b".into())
        );
        assert!(matches!(
            &lex("\"x's \\{y}\"").unwrap()[0].tok,
            Tok::TemplateStr { parts, .. } if parts[0] == "x's "
        ));
    }

    #[test]
    fn a_string_literal_holds_a_nul() {
        for src in [
            "\"a\0b\"",
            "\"\"\"a\0b\"\"\"",
            "\"a\\u{0}b\"",
            "\"a\\u{00}b\"",
        ] {
            assert_eq!(lex(src).unwrap()[0].tok, Tok::Str("a\0b".into()), "{src:?}");
        }
        assert!(lex_with_trivia("\"a\0b\"").is_ok());
    }

    #[test]
    fn a_hole_in_a_quoted_string_literal_is_refused() {
        assert!(lex_quote("let s = \"a\0b\"").is_err());
        assert!(lex_quote("let s = \"a\\u{0}b\"").is_ok());
    }
}
