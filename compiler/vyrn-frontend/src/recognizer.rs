//! The recognizer: `vyrn.syntax`'s syntactic rules over the lexer's tokens, recording
//! what they match as [`Event`]s.
//!
//! [`rules`] is written from the grammar, and this module is the cursor it runs on.
//! [`file`] reads a file into a [`Run`], which [`crate::parser`], the tree builder,
//! reads afterwards; [`recognize`] and [`recognize_hole`] return the refusals and the
//! words a rule consumed, which [`crate::classify`] reads.
//!
//! The grammar states shape only. The rows that need a value, a count or a name
//! comparison are raised here, in [`Recognizer::closed`], as the rule that holds them
//! closes: the cursor then stands where recovery must start, and no later text of
//! that statement or declaration has been refused.
//!
//! Protocol between the two files. A rule's method returns `Ok(false)` with the
//! cursor and the events unmoved, or `Err` with the cursor where the refusal arose.
//! `?` unwinds past the code that restores the flags and the nesting depth, so each
//! catch site, [`Recognizer::look`], [`Recognizer::attempt`] and
//! [`Recognizer::many_recovering`], restores them. The recognizer allocates only its
//! event, refusal and hole buffers, a refusal's text, and the tokens of a hole.

#[rustfmt::skip]
#[allow(unused_variables, unused_parens, clippy::all)]
mod rules;

pub use rules::{Group, Hook, Kind, LISTS};

use crate::ast::{Capability, OPEN_RULE_NAME};
use crate::diagnostics::Diagnostic;
use crate::lexer::{self, Hole, Tok, Token};
use crate::parser::{self, StoreShape};
use crate::rules::{rule, Rule};
use std::collections::HashSet;

/// What a rule returns: whether it matched. An `Err` is a refusal; the diagnostic
/// is in [`Recognizer::refusal`] unless a catch site will discard it.
type R = Result<bool, Refused>;

struct Refused;

/// What a run records, in the order its rules matched, so in source order. An index
/// is of a token of the run's slice. A predicate records nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A rule of [`Kind`] opens, at this token.
    Open(Kind, u32),
    /// The rule the `Open` at this event index opened closes.
    Close(u32),
    /// A rule consumed this token.
    Token(u32),
    /// A rule consumed what a split left of this `>>`, `>=` or `>>=`: its text
    /// past the first `>`.
    Rest(u32),
    /// A rule consumed the `=` two splits left of this `>>=`.
    Tail(u32),
    /// A rule consumed this identifier as a word: a contextual word.
    Word(u32),
    /// A rule consumed this reserved word as a field's name.
    Name(u32),
    /// A rule consumed this identifier as a type name the declaration binds.
    Bound(u32),
    /// The string just consumed has a hole: this index of the run's [`HoleRun`]s.
    Hole(u32),
    /// A skim left a body unread: this index of [`Run::skips`].
    Skipped(u32),
    /// A declaration closed.
    Item,
}

/// A hook's rule that matched, in a reader's run: the token it opened at, the token it
/// stopped before, and how many `>` of that token have gone.
#[derive(Debug, Clone, Copy)]
pub struct Spanned {
    pub hook: Hook,
    pub from: u32,
    pub to: u32,
    pub split: u8,
    /// The event count as the rule closed: a backtrack below it drops the rule.
    events: u32,
}

/// What a [`Laid`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// One item of a `many`.
    Item,
    /// A whole `many`: items with nothing between them.
    Lines,
    /// A whole `list`: items with a separator between them, and after the last if it
    /// is written.
    List,
    /// One item of a `list`.
    Element,
    /// A `,` and the item after it, where a rule repeats the two.
    After,
    /// One link of a chain: an item of a `many` that counts toward `nest`.
    Link,
    /// The text of a grouped rule that holds no list.
    Whole,
    /// The text a recovery left unread.
    Unread,
}

/// A list of the grammar or a piece of one, for a reader that lays the text out.
#[derive(Debug, Clone, Copy)]
pub struct Laid {
    pub form: Form,
    pub group: Group,
    /// The token it starts at, and the token it stops before.
    pub from: u32,
    pub to: u32,
    /// The event count as it closed: a backtrack below it drops it.
    events: u32,
}

/// The level of a binary operator, loosest first.
pub fn operator_level(tok: &Tok) -> Option<usize> {
    Recognizer::_expr_level(tok).map(|l| l.0)
}

/// The lists of a file, in the order they closed, and the token its value starts at where
/// the file ends with one: a `.von` file is its imports and then an expression.
pub fn layout(tokens: &[Token]) -> (Vec<Laid>, Option<u32>) {
    let answers = HashSet::new();
    let read = |tokens, rule: fn(&mut Recognizer) -> R| {
        let mut r = Recognizer::over(tokens, Cx::plain(&answers), &[]);
        r.keep_laid = true;
        let whole = matches!(rule(&mut r), Ok(true)) && *r.peek() == Tok::Eof;
        (r.laid, whole)
    };
    let (mut laid, _) = read(tokens, |r| r._module());
    let Some(unread) = laid.iter().position(|l| l.form == Form::Unread) else {
        return (laid, None);
    };
    let first = laid[unread].from as usize;
    let docs = tokens[first..]
        .iter()
        .take_while(|t| matches!(t.tok, Tok::Doc(_)))
        .count();
    let value = first + docs;
    let (inner, true) = read(&tokens[value..], |r| r._expr()) else {
        return (laid, None);
    };
    laid.truncate(unread);
    let value = value as u32;
    laid.extend(inner.into_iter().map(|l| Laid {
        from: l.from + value,
        to: l.to + value,
        ..l
    }));
    let end = tokens.len() as u32 - 1;
    let item = |form, from| Laid {
        form,
        group: Group::Module,
        from,
        to: end,
        events: 0,
    };
    laid.push(item(Form::Item, first as u32));
    laid.push(item(Form::Lines, 0));
    (laid, Some(value))
}

/// A run's record, read by [`crate::parser`].
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub toks: &'a [Token],
    pub events: &'a [Event],
    pub holes: &'a [HoleRun],
}

/// The record of one interpolation hole.
#[derive(Default)]
pub struct HoleRun {
    pub toks: Vec<Token>,
    pub events: Vec<Event>,
    pub holes: Vec<HoleRun>,
}

/// What a file's run found.
pub(crate) struct Run {
    pub events: Vec<Event>,
    pub holes: Vec<HoleRun>,
    /// The tokens of each body a skim left unread.
    pub skips: Vec<std::ops::Range<usize>>,
    pub errors: Vec<Diagnostic>,
    /// The method-form builtin spellings the closed declarations answer to.
    pub answered: Vec<String>,
}

/// What a run reads from the module around its tokens.
#[derive(Clone, Copy)]
pub struct Cx<'a> {
    /// The method-form builtin spellings the module answers to, and an `Int` or `UInt` it binds ([`Run::answered`]).
    pub answers: &'a HashSet<String>,
    /// An imported module's parse: each `test` and `bench` block is skipped.
    pub imported: bool,
    /// Each top-level function's body is skipped.
    pub skim: bool,
}

impl<'a> Cx<'a> {
    pub fn plain(answers: &'a HashSet<String>) -> Cx<'a> {
        Cx {
            answers,
            imported: false,
            skim: false,
        }
    }
}

/// What a run found, for a reader that builds no tree.
pub struct Recognized {
    /// The refusals, sorted by line and column.
    pub errors: Vec<Diagnostic>,
    /// The tokens a rule consumed as a word, sorted, with those of text a recovery
    /// dropped.
    pub words: Vec<usize>,
    /// The reserved words a rule consumed as a field's name, sorted.
    pub names: Vec<usize>,
    /// The `<` of each list of type arguments a call gives, sorted.
    pub type_args: Vec<usize>,
}

/// Recognizes a file. `tokens` ends in `Eof`, as [`lexer::lex`] leaves it.
pub fn recognize(tokens: &[Token]) -> Recognized {
    let answers = HashSet::new();
    run(tokens, Cx::plain(&answers), |r| r._module())
}

/// Recognizes one expression, the whole of an interpolation hole. A token after
/// the expression is no refusal here: the file's run states it.
pub fn recognize_hole(tokens: &[Token]) -> Recognized {
    let answers = HashSet::new();
    run(tokens, Cx::plain(&answers), |r| r._expr())
}

fn run<'t>(
    tokens: &'t [Token],
    cx: Cx<'t>,
    rule: impl FnOnce(&mut Recognizer<'t>) -> R,
) -> Recognized {
    let mut r = Recognizer::over(tokens, cx, &[]);
    r.keep_words = true;
    let _ = rule(&mut r);
    let errors = r.sorted_refusals();
    let mut words = std::mem::take(&mut r.dropped_words);
    let run_words = r.events.iter().filter_map(|e| match e {
        Event::Word(i) => Some(*i as usize),
        _ => None,
    });
    words.extend(run_words);
    words.sort_unstable();
    let mut type_args: Vec<usize> = (r.events.iter())
        .filter_map(|e| match e {
            Event::Open(Kind::TypeArgs, i) => Some(*i as usize),
            _ => None,
        })
        .collect();
    type_args.sort_unstable();
    let mut names: Vec<usize> = (r.events.iter())
        .filter_map(|e| match e {
            Event::Name(i) => Some(*i as usize),
            _ => None,
        })
        .collect();
    names.sort_unstable();
    Recognized {
        errors,
        words,
        names,
        type_args,
    }
}

/// What a reader starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Module,
    Type,
}

/// Reads `tokens` from `start` and returns each hook's rule that matched, in the order
/// the rules closed. A declaration a recovery dropped has none, and a function's body
/// stays unread, so a mistake in it does not drop the function. A `Type` that does not
/// read has none at all.
pub fn nodes(tokens: &[Token], start: Start) -> Vec<Spanned> {
    let answers = HashSet::new();
    let cx = Cx {
        skim: true,
        ..Cx::plain(&answers)
    };
    let mut r = Recognizer::over(tokens, cx, &[]);
    r.keep_nodes = true;
    let read = match start {
        Start::Module => r._module(),
        // A `type` declaration's record: a field may refine its type.
        Start::Type => {
            r.flags.collect = true;
            r._type()
        }
    };
    if matches!(read, Ok(true)) {
        r.nodes
    } else {
        Vec::new()
    }
}

/// Splits a text that mixes declarations and statements, as one entry of `vyrn repl` may:
/// each item's tokens, and whether it is a declaration. A `let` is a statement here.
///
/// # Errors
///
/// The refusal of the first item that does not read. One at the `Eof` token means that the
/// text ends inside an item.
pub fn pieces(tokens: &[Token]) -> Result<Vec<(std::ops::Range<usize>, bool)>, Diagnostic> {
    let answers = HashSet::new();
    let mut r = Recognizer::over(tokens, Cx::plain(&answers), &[]);
    let mut out = Vec::new();
    while !matches!(r.peek(), Tok::Eof) {
        let from = r.cur.at as usize;
        while matches!(r.peek(), Tok::Doc(_)) {
            r.bump();
        }
        let start = r.save();
        let declares = matches!(r._decl_start(), Ok(true));
        r.back(start);
        r.refusal = None;
        let read = match declares {
            true => r._item(),
            false => r._stmt(),
        };
        // A block or a list of declarations keeps the refusals it recovered from.
        if !matches!(read, Ok(true)) || !r.errors.is_empty() || !r.decl_errors.is_empty() {
            if r.refusal.is_none() {
                let at = (r.token().line, r.token().col);
                let _ = r.refuse_past(at, |r| rule!(UnexpectedToken, found = r.found()));
            }
            let refusals = r.sorted_refusals();
            return Err(refusals.into_iter().next().expect("a refusal was recorded"));
        }
        out.push((from..r.cur.at as usize, declares));
    }
    Ok(out)
}

/// Reads a file.
pub(crate) fn file(tokens: &[Token], cx: Cx<'_>) -> Run {
    let mut r = Recognizer::over(tokens, cx, &[]);
    let _ = r._module();
    let errors = r.sorted_refusals();
    Run {
        events: r.events,
        holes: r.holes,
        skips: r.skips,
        errors,
        answered: r.answered,
    }
}

/// Reads a function body, as [`parser::body`] asks, into its events and holes
/// unless it holds a refusal. `scope` holds the type parameters the body sees
/// and `ctors` the constructor parameters among them. The refusals of its statements come first, in
/// the order they arose, and the body's own last.
pub(crate) fn block(
    tokens: &[Token],
    cx: Cx<'_>,
    scope: &[&str],
    ctors: &[&str],
) -> Result<(Vec<Event>, Vec<HoleRun>), Vec<Diagnostic>> {
    let mut r = Recognizer::over(tokens, cx, scope);
    r.ctors.extend(ctors);
    let result = r._block();
    let mut errors = std::mem::take(&mut r.errors);
    if !matches!(result, Ok(true)) {
        if result.is_ok() {
            let _ = r.expected("LBrace");
        }
        errors.extend(r.refusal.take().map(|d| *d));
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok((r.events, r.holes))
}

/// The first refusal of `tokens` read as a code quote's text ([`lexer::lex_quote`]).
pub(crate) fn quote_refusal(tokens: &[Token], answers: &HashSet<String>) -> Option<Diagnostic> {
    let mut r = Recognizer::over(tokens, Cx::plain(answers), &[]);
    let _ = r._quote();
    r.sorted_refusals().into_iter().next()
}

/// Reads the one type in `tokens`, or `None`.
pub(crate) fn read_type<T>(
    tokens: &[Token],
    answers: &HashSet<String>,
    read: impl FnOnce(View<'_>) -> T,
) -> Option<T> {
    let mut r = Recognizer::over(tokens, Cx::plain(answers), &[]);
    matches!(r._type(), Ok(true)).then(|| read(r.view()))
}

/// A place in the tokens: the token, and how many `>` of it have gone.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct Cursor {
    /// An index below the slice's length: the last token is `Eof`, and no move
    /// passes it.
    at: u32,
    split: u8,
}

/// Where a label matched.
#[derive(Clone, Copy)]
struct Capture {
    from: Cursor,
    to: Cursor,
}

/// What a sequence restores when it fails.
#[derive(Clone, Copy)]
struct Save {
    cur: Cursor,
    events: u32,
}

/// What a catch site restores: the state `?` unwinds past, too.
#[derive(Clone, Copy)]
struct Catch {
    save: Save,
    flags: rules::Flags,
    depth: u32,
}

/// A contract member the running contract has read.
struct Member<'t> {
    name: &'t str,
    value: bool,
    line: usize,
}

struct Recognizer<'t> {
    toks: &'t [Token],
    cx: Cx<'t>,
    cur: Cursor,
    flags: rules::Flags,
    /// The `nest` rules running.
    depth: u32,
    /// The predicates running. Inside one a sequence never commits, no token's holes
    /// are parsed and no event is recorded.
    looking: u32,
    /// The catch sites running that discard a refusal, so none is built.
    quiet: u32,
    /// The refusal `Err` carries, when `quiet` is 0.
    refusal: Option<Box<Diagnostic>>,
    /// The refusals a declaration's recovery recorded. They sort before `errors`
    /// at one token.
    decl_errors: Vec<Diagnostic>,
    /// The refusals a statement's recovery recorded.
    errors: Vec<Diagnostic>,
    events: Vec<Event>,
    holes: Vec<HoleRun>,
    /// Whether a reader wants the words of the text a recovery drops.
    keep_words: bool,
    /// Whether a reader wants [`Recognizer::nodes`].
    keep_nodes: bool,
    nodes: Vec<Spanned>,
    /// Whether a reader wants [`Recognizer::laid`].
    keep_laid: bool,
    laid: Vec<Laid>,
    /// The words of the text a recovery dropped from `events`.
    dropped_words: Vec<usize>,
    /// See [`Run::skips`].
    skips: Vec<std::ops::Range<usize>>,
    /// See [`Run::answered`].
    answered: Vec<String>,
    /// The names a type reads as bound here: the type parameters and the associated
    /// types of the declaration running, which a hole inherits.
    scope: Vec<&'t str>,
    /// The names of `scope` that are constructor parameters, `F` of `F<_>`:
    /// the only bound names that take type arguments.
    ctors: Vec<&'t str>,
    /// How many of `scope` are type parameters: the rest are associated types.
    params: usize,
    /// The tokens an `@e` split: they stay split when the `@e` fails, as the first
    /// reading of `sort<Asc<Int64>= 1` leaves an `=` behind it.
    kept_splits: Vec<u32>,
    /// The capability and the name of the method running.
    receiver: Capability,
    method: &'t str,
    /// The lengths of `scope` and `params` as the member running began: its
    /// binder's names leave scope as it closes.
    opened: (usize, usize),
    /// Whether the method running declared a capability result.
    projection: bool,
    /// Whether the impl running is read whole: it binds an associated type,
    /// which a member's parse resolves, or implements a protocol whose
    /// members the language calls unspelled ([`crate::prelude::plays_role`]).
    whole: bool,
    /// The contract running and its members so far.
    contract: &'t str,
    members: Vec<Member<'t>>,
}

/// The token a split `>>` leaves.
static GT: Tok = Tok::Gt;
/// The token a split `>=` leaves.
static EQ: Tok = Tok::Eq;
/// The token a first split of `>>=` leaves.
static GE: Tok = Tok::GtEq;

impl<'t> Recognizer<'t> {
    fn over(toks: &'t [Token], cx: Cx<'t>, scope: &[&'t str]) -> Self {
        // Every recovery loop ends at `Eof`, so a slice without it would never end.
        assert!(
            matches!(toks.last(), Some(t) if t.tok == Tok::Eof),
            "the tokens end in Eof"
        );
        Recognizer {
            toks,
            cx,
            cur: Cursor { at: 0, split: 0 },
            flags: rules::Flags::default(),
            depth: 0,
            looking: 0,
            quiet: 0,
            refusal: None,
            decl_errors: Vec::new(),
            errors: Vec::new(),
            events: Vec::with_capacity(toks.len()),
            holes: Vec::new(),
            keep_words: false,
            keep_nodes: false,
            nodes: Vec::new(),
            keep_laid: false,
            laid: Vec::new(),
            dropped_words: Vec::new(),
            skips: Vec::new(),
            answered: Vec::new(),
            scope: scope.to_vec(),
            ctors: Vec::new(),
            params: scope.len(),
            kept_splits: Vec::new(),
            receiver: Capability::Read,
            method: "",
            opened: (0, 0),
            projection: false,
            whole: false,
            contract: "",
            members: Vec::new(),
        }
    }

    fn view(&self) -> View<'_> {
        View {
            toks: self.toks,
            events: &self.events,
            holes: &self.holes,
        }
    }

    fn sorted_refusals(&mut self) -> Vec<Diagnostic> {
        let mut errors = std::mem::take(&mut self.decl_errors);
        errors.extend(self.refusal.take().map(|d| *d));
        errors.append(&mut self.errors);
        // The sort is stable: two refusals at one token stay in the order above.
        errors.sort_by_key(|d| (d.line, d.col));
        errors
    }

    #[inline]
    fn token(&self) -> &'t Token {
        &self.toks[self.cur.at as usize]
    }

    /// The token at the cursor; what is left of it after a split.
    #[inline]
    fn peek(&self) -> &'t Tok {
        let tok = &self.token().tok;
        match (self.cur.split, tok) {
            (0, _) => tok,
            (1, Tok::ShrEq) => &GE,
            (_, Tok::GtEq | Tok::ShrEq) => &EQ,
            _ => &GT,
        }
    }

    /// Moves past the token at the cursor. At `Eof` the cursor stays.
    #[inline]
    fn bump(&mut self) {
        let at = (self.cur.at + 1).min(self.toks.len() as u32 - 1);
        let split = self.kept_splits.iter().filter(|k| **k == at).count() as u8;
        self.cur = Cursor { at, split };
    }

    #[inline]
    fn record(&mut self, event: Event) {
        if self.looking == 0 {
            self.events.push(event);
        }
    }

    /// Consumes the token at the cursor and records it.
    #[inline]
    fn take(&mut self) {
        self.record(match self.cur.split {
            0 => Event::Token(self.cur.at),
            1 => Event::Rest(self.cur.at),
            _ => Event::Tail(self.cur.at),
        });
        self.bump();
    }

    /// Consumes the unit token `want`.
    #[inline]
    fn eat(&mut self, want: &Tok) -> bool {
        let hit = std::mem::discriminant(self.peek()) == std::mem::discriminant(want);
        if hit {
            self.take();
        }
        hit
    }

    #[inline]
    fn eat_if(&mut self, hit: bool) -> bool {
        if hit {
            self.take();
        }
        hit
    }

    /// Consumes the identifier here as a word, if `hit`.
    #[inline]
    fn word_if(&mut self, hit: bool) -> bool {
        if hit {
            self.record(Event::Word(self.cur.at));
            self.bump();
        }
        hit
    }

    /// Consumes the identifier or the reserved word here as a field's name.
    #[inline]
    fn field_name(&mut self) -> bool {
        match self.peek() {
            Tok::Ident(_) => self.take(),
            t if t.is_word() => {
                self.record(Event::Name(self.cur.at));
                self.bump();
            }
            _ => return false,
        }
        true
    }

    /// Consumes the identifier `word` and records it as a word.
    #[inline]
    fn word(&mut self, word: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Ident(name) if name == word);
        if hit {
            self.record(Event::Word(self.cur.at));
            self.bump();
        }
        hit
    }

    /// Opens a rule's node and returns its event index.
    #[inline]
    fn open(&mut self, kind: Kind) -> u32 {
        let at = self.events.len() as u32;
        self.record(Event::Open(kind, self.cur.at));
        at
    }

    /// Closes the node `open` opened, or drops it where its rule did not match.
    #[inline]
    fn close(&mut self, open: u32, hit: bool) {
        if !hit {
            self.cut_events(open as usize);
        } else {
            self.record(Event::Close(open));
        }
    }

    /// The event index the next event takes.
    #[inline]
    fn mark(&self) -> u32 {
        self.events.len() as u32
    }

    /// Skips the rule `hook` opens without reading it, where the run skims.
    fn skipped(&mut self, hook: Hook) -> Option<R> {
        let skip = match hook {
            // A projection is never flattened, so its body is read.
            // A proved function's body is read: its proof checks it, and the
            // fact walk reads a law's step (`vyrn_lower::laws`).
            Hook::SkimBody => {
                self.cx.skim && !self.projection && !self.whole && !self.proof_follows()
            }
            Hook::TestBody => self.cx.imported,
            Hook::OwnBody => self.cx.imported && self.only_intrinsics(),
            _ => false,
        };
        skip.then(|| {
            let start = self.cur;
            let hit = self.skip_braces();
            if matches!(hit, Ok(true)) {
                self.node(hook, start);
            }
            hit
        })
    }

    /// Whether the block at the cursor is a law's: one with no statement but
    /// a call, which `proof {` follows. A longer proved body is skimmed as
    /// any other, as its proof runs in its own module's load.
    fn proof_follows(&self) -> bool {
        if !matches!(self.peek(), Tok::LBrace) {
            return false;
        }
        let mut depth = 0usize;
        let mut k = 0;
        loop {
            match self.ahead(k) {
                Tok::Let | Tok::If | Tok::While | Tok::For | Tok::Match | Tok::Return => {
                    return false
                }
                Tok::LBrace => depth += 1,
                Tok::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Eof => return false,
                _ => {}
            }
            k += 1;
        }
        matches!(self.ahead(k + 1), Tok::Ident(w) if w == "proof")
            && matches!(self.ahead(k + 2), Tok::LBrace)
    }

    /// Records for a reader that the rule of `hook` matched from `start` to the cursor.
    fn node(&mut self, hook: Hook, start: Cursor) {
        if self.keep_nodes && self.looking == 0 {
            self.nodes.push(Spanned {
                hook,
                from: start.at,
                to: self.cur.at,
                split: self.cur.split,
                events: self.events.len() as u32,
            });
        }
    }

    /// Records a list or a piece of one that started at `from` and ends here.
    #[inline]
    fn laid(&mut self, form: Form, group: Group, from: Cursor) {
        if self.keep_laid && self.looking == 0 {
            self.laid.push(Laid {
                form,
                group,
                from: from.at,
                to: self.cur.at,
                events: self.events.len() as u32,
            });
        }
    }

    /// Whether the `{ .. }` group at the cursor declares only `intrinsic fn`
    /// members: each `fn` outside its parentheses and inner braces follows
    /// `intrinsic`, and one does. A `fn` type in a result fails it, so the
    /// group is read.
    fn only_intrinsics(&self) -> bool {
        let toks = &self.toks[self.cur.at as usize..];
        let (mut braces, mut parens, mut members) = (0usize, 0usize, 0usize);
        for (i, t) in toks.iter().enumerate() {
            match &t.tok {
                Tok::LBrace => braces += 1,
                Tok::RBrace if braces == 1 => return members > 0,
                Tok::RBrace => braces -= 1,
                Tok::LParen => parens += 1,
                Tok::RParen => parens = parens.saturating_sub(1),
                Tok::Fn if braces == 1 && parens == 0 => {
                    let after = i.checked_sub(1).map(|j| &toks[j].tok);
                    if !matches!(after, Some(Tok::Ident(w)) if w == "intrinsic") {
                        return false;
                    }
                    members += 1;
                }
                Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    /// Moves past one `{ .. }` group without reading it.
    fn skip_braces(&mut self) -> R {
        if !matches!(self.peek(), Tok::LBrace) {
            return Ok(false);
        }
        let start = self.cur.at as usize;
        self.bump();
        let mut depth = 1usize;
        while depth > 0 {
            match self.peek() {
                Tok::LBrace => depth += 1,
                Tok::RBrace => depth -= 1,
                // The refusal an unclosed block's parse states.
                Tok::Eof => return self.expected("RBrace"),
                _ => {}
            }
            self.bump();
        }
        self.record(Event::Skipped(self.skips.len() as u32));
        self.skips.push(start..self.cur.at as usize);
        Ok(true)
    }

    /// Reads the rule `hook` that matched from `start`, with its events from `open`,
    /// and raises the rows that rule holds.
    fn closed(&mut self, hook: Hook, open: u32, start: Cursor) -> Result<(), Refused> {
        self.node(hook, start);
        let toks = self.toks;
        let quote = self.flags.quote;
        // A word that holds a hole names nothing yet, so it matches no other word.
        let name = |at: u32| match &toks[at as usize].tok {
            Tok::Ident(name) if !(quote && name.contains('\0')) => name.as_str(),
            _ => "",
        };
        let first = &toks[start.at as usize];
        let open = open as usize;
        match hook {
            Hook::TName => {
                let name = name(start.at);
                // The name would mean the parameter alone and the built-in type before `<`.
                if crate::spelled::is_built_in(name) {
                    let at = (first.line, first.col);
                    self.refuse(at, |_| rule!(RedefinesBuiltinType, name))?;
                }
                self.bind(name);
                self.params = self.scope.len();
            }
            Hook::IHead => {
                let aname = name(start.at + 1);
                if self.scope[..self.params].contains(&aname) {
                    let at = (first.line, first.col);
                    self.refuse(at, |_| rule!(ImplAssocTypeClash, aname))?;
                }
            }
            Hook::IBind => {
                self.whole = true;
                self.bind(name(start.at + 1));
            }
            Hook::IProto => self.whole |= crate::prelude::plays_role(name(start.at)),
            Hook::CtorHole => self.ctors.extend(self.scope.last()),
            Hook::TypeName => {
                let bound = self.scope.contains(&name(start.at));
                self.flags.scoped = bound && !self.ctors.contains(&name(start.at));
                if bound && self.looking == 0 {
                    self.events[open] = Event::Bound(start.at);
                }
            }
            Hook::PName | Hook::MName => {
                self.method = name(start.at);
                self.opened = (self.scope.len(), self.params);
                if matches!(hook, Hook::PName) {
                    self.answers_to(name(start.at));
                }
            }
            Hook::OName => self.method = name(start.at),
            Hook::OFn => self.projection = false,
            Hook::PMethod => self.close_member(),
            Hook::Recv => {
                self.receiver = match self.cur == start {
                    true => Capability::Read,
                    false => Capability::from_word(name(start.at)).unwrap_or(Capability::Read),
                };
            }
            Hook::RCap => {
                let rc = Capability::from_word(name(start.at)).unwrap_or(Capability::Read);
                // A projection's capabilities must agree: `-> read T` needs `read self` and
                // `-> modify T` needs `modify self`. `consume self` pairs with neither,
                // because the receiver must outlive the access.
                if self.receiver != rc {
                    let (at, method, want) = ((first.line, first.col), self.method, rc.word());
                    self.refuse(at, |_| rule!(ProjectionReceiver, name = method, want))?;
                }
                self.projection = true;
            }
            Hook::IMethod => {
                self.flags.methods |= !self.projection;
                self.projection = false;
                self.close_member();
            }
            Hook::StmtExpr => {
                self.flags.place = false;
                let applies = parser::stored_op(self.peek()).is_some();
                if matches!(self.peek(), Tok::Eq) || applies {
                    let shape = parser::store_shape(self.view(), open, applies, self.cx.answers);
                    let at = (first.line, self.here().1);
                    match shape {
                        StoreShape::Place => self.flags.place = true,
                        StoreShape::OverIndex => {
                            self.refuse(at, |_| Rule::IndexAssignTarget {})?;
                        }
                        StoreShape::OverField => {
                            self.refuse(at, |_| Rule::FieldAssignTarget {})?;
                        }
                        StoreShape::Value => {}
                    }
                }
            }
            Hook::PlainStmt => {
                let Some(&Event::Close(expr)) = self.events.get(open.wrapping_sub(1)) else {
                    return Ok(());
                };
                let semi = matches!(self.events.get(open), Some(Event::Token(_)));
                let stop = self.cur.at as usize - semi as usize;
                let expr = expr as usize;
                let Event::Open(_, from) = self.events[expr] else {
                    unreachable!("a Close names its Open")
                };
                if self.names_a_rebuild(stop, from as usize)
                    && !parser::push_has_place(self.view(), expr, self.cx.answers)
                {
                    let at = (toks[from as usize].line, self.here().1);
                    self.refuse(at, |_| Rule::PushNoPlace {})?;
                }
            }
            Hook::AwaitTail => {
                if !parser::await_marks(self.view(), open, self.cx.answers) {
                    self.refuse((first.line, first.col), |_| Rule::AwaitNotCall {})?;
                }
            }
            Hook::ForkTail => {
                if !parser::fork_marks(self.view(), open, self.cx.answers) {
                    let operand = self.spell(&toks[start.at as usize + 1..self.cur.at as usize]);
                    self.refuse((first.line, first.col), |_| rule!(ForkNotCall, operand))?;
                }
            }
            Hook::RefLet => {
                let (pat, _, has_else) = parser::ref_let_parts(self.view(), open, self.cx.answers);
                let at = (toks[start.at as usize - 1].line, first.col);
                if pat.has_alternatives() {
                    self.refuse(at, |_| rule!(LetAlternatives))?;
                }
                if let Some((variant, payloads)) = pat.variant() {
                    if payloads == 0 && !has_else {
                        self.refuse(at, |_| rule!(LetEmptyVariant, variant))?;
                    }
                }
            }
            Hook::CName => {
                self.contract = name(start.at);
                self.members.clear();
            }
            Hook::CLet => self.member(name(start.at + 1), true, first.line)?,
            Hook::CFn => {
                let member = match toks[start.at as usize + 1].tok {
                    Tok::Star => OPEN_RULE_NAME,
                    _ => name(start.at + 1),
                };
                self.member(member, false, first.line)?;
            }
            Hook::TypeDecl => {
                let wheres = self.events[open..]
                    .iter()
                    .any(|e| matches!(e, Event::Token(i) if toks[*i as usize].tok == Tok::Where));
                if wheres {
                    let view = self.view();
                    if let Some(name) =
                        parser::inline_where_outside_record(view, open, self.cx.answers)
                    {
                        let at = (first.line, first.col);
                        self.refuse(at, |_| rule!(InlineWhereBase, name))?;
                    }
                }
            }
            Hook::DeclName | Hook::ImportName => {
                // `{ Int as Whole }` binds the second name.
                let bound = name(self.cur.at - 1);
                // The home's `intrinsic type Int<N>` declares the built-in one.
                let at = start.at as usize;
                let home = at >= 2
                    && toks[at - 1].tok == Tok::Type
                    && matches!(&toks[at - 2].tok, Tok::Ident(w) if w == "intrinsic");
                if crate::types::is_sized(&bound) && !home {
                    self.answered.push(bound.to_string());
                }
            }
            Hook::SkimBody | Hook::TestBody | Hook::OwnBody => {}
            Hook::Module
            | Hook::Item
            | Hook::Export
            | Hook::GenFn
            | Hook::MutFn
            | Hook::Import
            | Hook::Source
            | Hook::FnDecl
            | Hook::Params
            | Hook::Param
            | Hook::Ret
            | Hook::Type
            | Hook::Field => {}
        }
        Ok(())
    }

    /// Takes the names the closing member's binder bound out of scope.
    fn close_member(&mut self) {
        let (scope, params) = self.opened;
        self.scope.truncate(scope);
        self.ctors.retain(|c| self.scope.contains(c));
        self.params = params;
    }

    /// Adds `name` to the names a type reads as bound. A word that holds a hole binds
    /// nothing.
    fn bind(&mut self, name: &'t str) {
        if !name.is_empty() {
            self.scope.push(name);
        }
    }

    /// Records that a protocol of the module declares the member `name`,
    /// if it spells a builtin that gives its receiver back
    /// ([`crate::prelude::rebuilds`]): the tree of a statement `recv.m(..)` depends
    /// on whose `m` it is, so with `m` among these it is the module's. Any other name
    /// waits for the type of its receiver (`Checker::call`).
    ///
    /// A function, an import or a value of that name takes nothing: a dot call never
    /// reaches it. A member of an `impl` takes nothing either: it answers its own
    /// receivers alone, and the check finds it there.
    fn answers_to(&mut self, name: &str) {
        if crate::prelude::method_builtin(name).is_some_and(crate::prelude::rebuilds) {
            self.answered.push(name.to_string());
        }
    }

    /// Whether the expression ending before token `stop` ends in a call of a name that
    /// could write an array back from a receiver the tree must read. The tree's own
    /// check runs only then: `x.push(v)` on a lone name has its place.
    fn names_a_rebuild(&self, stop: usize, first: usize) -> bool {
        let toks = &self.toks[..stop];
        if !matches!(toks.last(), Some(t) if t.tok == Tok::RParen) {
            return false;
        }
        let mut depth = 0usize;
        for at in (0..toks.len()).rev() {
            match toks[at].tok {
                Tok::RParen => depth += 1,
                Tok::LParen => {
                    depth -= 1;
                    if depth == 0 {
                        let lone_name = at == first + 3 && matches!(toks[first].tok, Tok::Ident(_));
                        return !lone_name
                            && matches!(at.checked_sub(1).map(|i| &toks[i].tok),
                            Some(Tok::Ident(name)) if parser::may_rebuild(name, self.cx.answers));
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// A name may repeat in a contract: the repeats are alternative signatures, and a
    /// module matches any one (a page's `head` varies). Refused: a second open rule,
    /// and one name as both a `let` and a `fn` member.
    fn member(&mut self, member: &'t str, value: bool, line: usize) -> Result<(), Refused> {
        if member.is_empty() {
            return Ok(());
        }
        let at = (line, self.here().1);
        let name = self.contract;
        if let Some(prev) = self.members.iter().find(|m| m.name == member) {
            let (prev_line, prev_value) = (prev.line, prev.value);
            if member == OPEN_RULE_NAME {
                self.refuse(at, |_| rule!(ContractOpenRuleTwice, name, line = prev_line))?;
            }
            if prev_value != value {
                self.refuse(at, |_| {
                    rule!(ContractMemberFormChange, name, member, line = prev_line)
                })?;
            }
            if value {
                self.refuse(at, |_| {
                    rule!(ContractMemberTwice, name, member, line = prev_line)
                })?;
            }
        }
        self.members.push(Member {
            name: member,
            value,
            line,
        });
        Ok(())
    }

    /// `splice`: passes a hole that stands for items of its list. It records nothing,
    /// so a tree a row reads holds none of them.
    fn splice(&mut self) -> bool {
        let hit = matches!(self.peek(), Tok::Ident(w) if w == "\0");
        if hit {
            self.bump();
        }
        hit
    }

    /// `split '>'`: takes one `>`. A `>>` leaves a `>`, a `>=` an `=` and a `>>=` a `>=`.
    fn close_gt(&mut self) -> bool {
        match self.peek() {
            Tok::Gt => self.take(),
            Tok::Shr | Tok::GtEq | Tok::ShrEq => {
                self.record(match self.cur.split {
                    0 => Event::Token(self.cur.at),
                    _ => Event::Rest(self.cur.at),
                });
                self.cur.split += 1;
                if self.quiet > 0 {
                    self.kept_splits.push(self.cur.at);
                }
            }
            _ => return false,
        }
        true
    }

    /// The token `k` places on from the cursor, or `Eof` past the end.
    #[inline]
    fn ahead(&self, k: usize) -> &'t Tok {
        let last = self.toks.len() - 1;
        &self.toks[(self.cur.at as usize + k).min(last)].tok
    }

    /// Whether the token at the cursor starts on the line of the token before it.
    fn no_newline(&self) -> bool {
        self.no_newline_at(0)
    }

    /// [`Recognizer::no_newline`] for the token `k` places on.
    #[inline]
    fn no_newline_at(&self, k: usize) -> bool {
        let last = self.toks.len() - 1;
        let at = (self.cur.at as usize + k).min(last);
        at == 0 || self.toks[at - 1].line == self.toks[at].line
    }

    #[inline]
    fn save(&self) -> Save {
        Save {
            cur: self.cur,
            events: self.events.len() as u32,
        }
    }

    #[inline]
    fn back(&mut self, to: Save) {
        self.cur = to.cur;
        self.cut_events(to.events as usize);
    }

    /// Takes the events back to `len`, with a reader's nodes that closed past them.
    fn cut_events(&mut self, len: usize) {
        self.events.truncate(len);
        if self.keep_nodes {
            while self.nodes.last().is_some_and(|n| n.events as usize > len) {
                self.nodes.pop();
            }
        }
        if self.keep_laid {
            while self.laid.last().is_some_and(|n| n.events as usize > len) {
                self.laid.pop();
            }
        }
    }

    /// Whether a sequence that started at `from` has committed.
    #[inline]
    fn committed(&self, from: Save) -> bool {
        self.looking == 0 && self.cur != from.cur
    }

    fn catch(&self) -> Catch {
        Catch {
            save: self.save(),
            flags: self.flags,
            depth: self.depth,
        }
    }

    /// Restores what `?` unwound past. The cursor stays for the caller to decide.
    fn uncatch(&mut self, c: Catch) {
        self.flags = c.flags;
        self.depth = c.depth;
    }

    /// `&e`: whether `e` matches here, moving nothing.
    #[inline]
    fn look(&mut self, e: impl FnOnce(&mut Self) -> R) -> bool {
        let c = self.catch();
        self.looking += 1;
        self.quiet += 1;
        let hit = matches!(e(self), Ok(true));
        self.looking -= 1;
        self.quiet -= 1;
        self.uncatch(c);
        self.back(c.save);
        hit
    }

    /// `@e`: `e`, or no match if it refuses.
    fn attempt(&mut self, e: impl FnOnce(&mut Self) -> R) -> bool {
        let c = self.catch();
        self.quiet += 1;
        let hit = matches!(e(self), Ok(true));
        self.quiet -= 1;
        self.uncatch(c);
        if !hit {
            self.back(c.save);
        }
        hit
    }

    /// `many item until until recover ..`: a refusal of an item is recorded and the
    /// loop resumes at the next statement, or with `decl` at the next token that
    /// starts a declaration outside braces. Each round moves the cursor or the loop
    /// stops: an item that matches empty ends it, and a recovery skips a token. A
    /// refused item's events go.
    fn many_recovering(
        &mut self,
        group: Group,
        until: impl Fn(&mut Self) -> bool,
        item: impl Fn(&mut Self) -> R,
        miss: impl Fn(&mut Self) -> R,
        decl: Option<impl Fn(&mut Self) -> R>,
    ) -> R {
        let from = self.cur;
        loop {
            if until(self) {
                self.laid(Form::Lines, group, from);
                return Ok(true);
            }
            if decl.is_some() {
                self.scope.clear();
                self.ctors.clear();
                self.params = 0;
                self.projection = false;
                self.whole = false;
            }
            let c = self.catch();
            let answered = self.answered.len();
            // This site records the refusal, even under an `@e` that discards the
            // refusal around it. The cursor of the `@e` moves back; the record stays.
            let quiet = self.quiet;
            if self.looking == 0 {
                self.quiet = 0;
            }
            let found = |me: &Self| (me.errors.len() + me.decl_errors.len(), me.laid.len());
            let (errors, lists) = found(self);
            let result = item(self);
            let result = match result {
                Ok(false) => miss(self),
                other => other,
            };
            self.quiet = quiet;
            match result {
                Ok(true) if self.cur == c.save.cur => return Ok(true),
                Ok(true) => {
                    // A stray token is refused and passed over as an item of its own.
                    let (after, laid) = found(self);
                    let form = match after > errors && laid == lists {
                        true => Form::Unread,
                        false => Form::Item,
                    };
                    self.laid(form, group, c.save.cur);
                    if decl.is_some() {
                        self.record(Event::Item);
                    }
                    continue;
                }
                _ => {}
            }
            self.uncatch(c);
            self.drop_events(c.save.events as usize);
            self.answered.truncate(answered);
            let refusal = self.refusal.take().map(|d| *d);
            match &decl {
                Some(starts) => {
                    self.decl_errors.extend(refusal);
                    self.sync_to_decl(starts);
                }
                None => {
                    self.errors.extend(refusal);
                    self.sync_to_stmt(c.save.cur);
                }
            }
            self.laid(Form::Unread, group, c.save.cur);
            if self.cur <= c.save.cur {
                return Ok(true);
            }
        }
    }

    /// Drops a refused item's events from `from` on, keeping its words for a reader
    /// that colours them.
    fn drop_events(&mut self, from: usize) {
        if self.keep_words {
            let words = self.events[from..].iter().filter_map(|e| match e {
                Event::Word(i) => Some(*i as usize),
                _ => None,
            });
            self.dropped_words.extend(words);
        }
        self.cut_events(from);
    }

    /// Skips one token, then to the next token at brace depth 0 that `starts`
    /// matches, or to `Eof`. Each round moves one token toward `Eof`.
    fn sync_to_decl(&mut self, starts: &impl Fn(&mut Self) -> R) {
        self.bump();
        let mut depth = 0u32;
        loop {
            match self.peek() {
                Tok::Eof => return,
                _ if depth == 0 && self.look(starts) => return,
                Tok::LBrace => depth += 1,
                Tok::RBrace => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.bump();
        }
    }

    /// Skips a failed statement's tokens to a token on a new line at this block's
    /// brace depth, past a `;` there outside the brackets the statement opened, to the
    /// block's `}`, or to `Eof`. A brace the statement consumed closes first, unless the
    /// text lacks a `}`: the block's own is then the next one. A statement that
    /// consumed nothing loses one token first. Each round moves one token toward `Eof`.
    fn sync_to_stmt(&mut self, start: Cursor) {
        if self.cur == start {
            self.bump();
        }
        let opened = |toks: &[Token], open: &[Tok], close: &[Tok]| {
            toks.iter().fold(0u32, |n, t| match &t.tok {
                t if open.contains(t) => n + 1,
                t if close.contains(t) => n.saturating_sub(1),
                _ => n,
            })
        };
        let taken = &self.toks[start.at as usize..self.cur.at as usize];
        let mut brackets = opened(
            taken,
            &[Tok::LParen, Tok::LBracket],
            &[Tok::RParen, Tok::RBracket],
        );
        let mut depth = opened(taken, &[Tok::LBrace], &[Tok::RBrace]);
        if depth > 0 && opened(self.toks, &[Tok::LBrace], &[Tok::RBrace]) > 0 {
            depth = 0;
        }
        loop {
            match self.peek() {
                Tok::Eof => return,
                Tok::LBrace => depth += 1,
                Tok::RBrace if depth == 0 => return,
                Tok::RBrace => depth -= 1,
                Tok::Semi if depth == 0 && brackets == 0 => {
                    self.bump();
                    return;
                }
                _ if depth == 0 && !self.no_newline() => return,
                Tok::LParen | Tok::LBracket => brackets += 1,
                Tok::RParen | Tok::RBracket => brackets = brackets.saturating_sub(1),
                _ => {}
            }
            self.bump();
        }
    }

    /// The line and column of the cursor. A split token stands a column on for each `>` gone.
    fn here(&self) -> (usize, usize) {
        let t = self.token();
        (t.line, t.col + self.cur.split as usize)
    }

    fn line_of(&self, c: Capture) -> usize {
        self.toks[c.from.at as usize].line
    }

    fn col_of(&self, c: Capture) -> usize {
        self.toks[c.from.at as usize].col
    }

    /// What a label matched, as a refusal prints it: a name, or the type it spells.
    fn text(&self, c: Capture) -> String {
        self.spell(&self.toks[c.from.at as usize..c.to.at as usize])
    }

    /// What `toks` print as in a refusal: a name, or the type they spell.
    fn spell(&self, toks: &[Token]) -> String {
        match toks {
            [Token {
                tok: Tok::Ident(name),
                ..
            }] => name.to_string(),
            toks => parser::type_text(toks, self.cx.answers),
        }
    }

    /// What the token here prints as in a refusal.
    fn found(&self) -> String {
        match self.peek() {
            Tok::Eof => "end of file".to_string(),
            tok => format!("`{}`", lexer::spelling(tok)),
        }
    }

    /// Refuses with `rule` at `at`, a line and a column.
    fn refuse(&mut self, at: (usize, usize), rule: impl FnOnce(&Self) -> Rule) -> R {
        if self.quiet == 0 {
            let d = Diagnostic::refusal(at.0, at.1, "parse", rule(self));
            self.refusal = Some(Box::new(d));
        }
        Err(Refused)
    }

    /// `^Row!`: refuses as [`Recognizer::refuse`] does, with the token here past the
    /// cursor.
    fn refuse_past(&mut self, at: (usize, usize), rule: impl FnOnce(&Self) -> Rule) -> R {
        let refused = self.refuse(at, rule);
        self.bump();
        refused
    }

    /// `~^Row`: records the refusal, skips one token, and goes on.
    fn skip(&mut self, at: (usize, usize), rule: impl FnOnce(&Self) -> Rule) {
        if self.quiet == 0 {
            let d = Diagnostic::refusal(at.0, at.1, "parse", rule(self));
            self.decl_errors.push(d);
        }
        self.bump();
    }

    /// The `string` token, with each hole read by `inner` unless a predicate is
    /// looking. A hole's refusal points at the token, or at the tag before it. The
    /// `vyrn` tag's skeleton is checked before any hole.
    fn string_token(
        &mut self,
        tagged: bool,
        inner: for<'a, 'b> fn(&'a mut Recognizer<'b>) -> R,
        wrap: fn(String) -> Rule,
        trailing: fn(&str) -> Rule,
    ) -> R {
        let tok = self.peek();
        if !matches!(tok, Tok::Str(_) | Tok::TemplateStr { .. }) {
            return Ok(false);
        }
        let at = match tagged {
            true => {
                let tag = &self.toks[self.cur.at as usize - 1];
                (tag.line, tag.col)
            }
            false => self.here(),
        };
        let quote = tagged
            && matches!(&self.toks[self.cur.at as usize - 1].tok, Tok::Ident(t) if t == "vyrn");
        self.take();
        if self.looking > 0 {
            return Ok(true);
        }
        let (parts, exprs): (&[String], &[Hole]) = match tok {
            Tok::Str(s) => (std::slice::from_ref(s), &[]),
            Tok::TemplateStr { parts, exprs } => (parts, exprs),
            _ => unreachable!("matched above"),
        };
        if quote {
            // The closing indentation that `lexer::dedent` dropped: with it went the first
            // newline and the last, so the source has two more than the parts and the holes.
            let end = self.toks[self.cur.at as usize - 1].end;
            let held = parts.iter().chain(exprs.iter().map(|h| &h.src));
            let held: usize = held.map(|t| t.matches('\n').count()).sum();
            let margin = (end.0 == at.0 + held + 2).then(|| end.1.saturating_sub(4));
            let found = parser::skeleton_refusal(parts, (at, margin), self.cx.answers);
            if let Some((rule, at)) = found {
                return self.refuse(at, |_| rule);
            }
        }
        for hole in exprs {
            match self.read_hole(hole, inner, wrap, trailing) {
                Ok(run) => {
                    self.record(Event::Hole(self.holes.len() as u32));
                    self.holes.push(run);
                }
                Err(rule) => return self.refuse(at, |_| rule),
            }
        }
        Ok(true)
    }

    /// Lexes and reads one hole. Its tokens count from its own line 1, column 1, so
    /// they move to where the hole stands, and a node's line and a lambda's key are its
    /// own. Its recovered refusals are its own and go with it. An interpolation in a
    /// quote's text may hold the quote's own hole.
    fn read_hole(
        &self,
        hole: &Hole,
        inner: for<'a, 'b> fn(&'a mut Recognizer<'b>) -> R,
        wrap: fn(String) -> Rule,
        trailing: fn(&str) -> Rule,
    ) -> Result<HoleRun, Rule> {
        let lex = match self.flags.quote {
            true => lexer::lex_quote,
            false => lexer::lex,
        };
        let mut toks = lex(&hole.src).map_err(|e| wrap(e.render()))?;
        for t in &mut toks {
            (t.line, t.col) = lexer::moved((t.line, t.col), (hole.line, hole.col));
            t.end = lexer::moved(t.end, (hole.line, hole.col));
        }
        let run = {
            let cx = Cx::plain(self.cx.answers);
            let mut sub = Recognizer::over(&toks, cx, &self.scope);
            sub.flags.quote = self.flags.quote;
            if inner(&mut sub).is_err() {
                let detail = sub.refusal.take().map_or_else(String::new, |d| d.message);
                return Err(wrap(detail));
            }
            if !matches!(sub.peek(), Tok::Eof) {
                return Err(trailing(hole.src.trim()));
            }
            (sub.events, sub.holes)
        };
        Ok(HoleRun {
            toks,
            events: run.0,
            holes: run.1,
        })
    }
}
