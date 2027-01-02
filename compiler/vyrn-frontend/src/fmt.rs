//! The formatter: where lines break, how deep they sit and what stands between two tokens.
//!
//! The printer reads [`lexer::scan`] and writes raw token texts, so a literal is
//! reproduced byte for byte. Safety invariant: the output's tokens are the input's, less
//! some `;` and with other `,` before a closer, and both parse to the same program; or
//! [`fmt`] returns an error and the caller leaves the file untouched.
//!
//! [`layout`] breaks the lines by the grammar's lists and the project's [`Style`].
//! [`wants_space`] sets the space between two tokens of a line, and each semicolon
//! [`semi_separates`] does not keep goes.

mod layout;
mod style;

pub use style::{Breaks, Style};

use crate::diagnostics::Diagnostic;
use crate::lexer::{self, Scan, Tok, Token, TrivKind};
use crate::parser;
use crate::recognizer::{self, Form, Laid};
use crate::rules::refuse;

/// Whether [`fmt`] formats the file `path`. It lexes Vyrn: another grammar, such as
/// a generator input's, would gain spaces inside every tag and sentence.
pub fn formats(path: &str) -> bool {
    path.ends_with(".vyrn") || path.ends_with(".von")
}

/// How often a layout is laid out again. Two rounds settle every file seen so far.
const ROUNDS: usize = 8;

/// Formats `source` by the rules of `style`. The input must lex but need not parse, so
/// format-on-save works on a broken file. Returns a lex error verbatim.
pub fn fmt(source: &str, style: &Style) -> Result<String, Diagnostic> {
    let text = Text::of(source, lexer::scan(source)?);
    let mut output = print(&text, style);
    // A formatted file prints as itself, so its tokens and its parse are its own.
    if output == source {
        return Ok(output);
    }
    // A break may call for one in a bracket that was settled before it, so the output is
    // laid out again until it prints as itself: a second run then changes nothing.
    let mut after = Vec::new();
    for _ in 0..ROUNDS {
        let again = Text::of(&output, lexer::scan(&output)?);
        let next = print(&again, style);
        after = again.tokens;
        if next == output {
            break;
        }
        output = next;
        after.clear();
    }
    if after.is_empty() {
        after = lexer::lex(&output)?;
    }
    let (before, value) = (text.tokens, text.value.map(|v| v as usize));
    match kept(&before, &after).is_some_and(|kept| same_parse(before, kept, value)) {
        true => Ok(output),
        false => Err(refuse!("fmt", 0, 0, FormatterInvariant)),
    }
}

/// What an [`Item`] of a file is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Token,
    /// A `///` line, which is a token of the parser's too.
    Doc,
    Comment,
}

/// A piece of the file that is printed as it stands.
#[derive(Clone, Copy)]
struct Item {
    kind: Kind,
    /// Whether space precedes it in the source.
    spaced: bool,
    /// The bytes of its text.
    from: u32,
    to: u32,
    /// The lines it starts and ends on.
    line: u32,
    end_line: u32,
    /// Its token, or for a comment the next one.
    token: u32,
}

/// A file as the formatter reads it: one scan, for the printer and the recognizer.
struct Text<'s> {
    source: &'s str,
    items: Vec<Item>,
    /// The parser's tokens, `Eof` last.
    tokens: Vec<Token>,
    /// The item of each token but `Eof`.
    at: Vec<u32>,
    /// The lists the grammar reads in it.
    laid: Vec<Laid>,
    /// The token the value of a `.von` file starts at.
    value: Option<u32>,
}

impl<'s> Text<'s> {
    fn of(source: &'s str, scan: Scan) -> Text<'s> {
        let mut token = 0;
        let items = (scan.items.iter())
            .map(|t| {
                let kind = match t.kind {
                    TrivKind::Tok(_) => Kind::Token,
                    TrivKind::Doc(_) => Kind::Doc,
                    TrivKind::Comment => Kind::Comment,
                };
                let at = token;
                token += u32::from(kind != Kind::Comment);
                Item {
                    kind,
                    spaced: t.space_before,
                    from: t.span.start as u32,
                    to: t.span.end as u32,
                    line: t.start_line as u32,
                    end_line: t.end_line as u32,
                    token: at,
                }
            })
            .collect::<Vec<Item>>();
        let tokens = lexer::tokens(scan);
        let at = (0..items.len() as u32)
            .filter(|&i| items[i as usize].kind != Kind::Comment)
            .collect();
        let (laid, value) = recognizer::layout(&tokens);
        Text {
            source,
            items,
            tokens,
            at,
            laid,
            value,
        }
    }

    /// The token the item `i` is; a comment and a doc line are none.
    fn tok(&self, i: usize) -> Option<&Tok> {
        let it = &self.items[i];
        (it.kind == Kind::Token).then(|| &self.tokens[it.token as usize].tok)
    }

    fn text(&self, i: usize) -> &'s str {
        &self.source[self.items[i].from as usize..self.items[i].to as usize]
    }
}

/// The tokens of `after` at the places they have in `before`, or `None` when `after` is not
/// `before` less some `;` and with other `,` before closers.
fn kept(before: &[Token], after: &[Token]) -> Option<(Vec<Token>, bool)> {
    let same = |a: &Tok, b: &Tok| match (a, b) {
        (Tok::TemplateStr { parts: p, exprs: e }, Tok::TemplateStr { parts: q, exprs: f }) => {
            p == q && e.len() == f.len() && e.iter().zip(f).all(|(x, y)| x.src == y.src)
        }
        _ => a == b,
    };
    let closer = |t: Option<&Token>| {
        matches!(
            t.map(|t| &t.tok),
            Some(Tok::RParen | Tok::RBracket | Tok::RBrace)
        )
    };
    let tagged = |ts: &[Token], i: usize| {
        i > 0
            && matches!(ts[i].tok, Tok::Str(_) | Tok::TemplateStr { .. })
            && matches!(ts[i - 1].tok, Tok::Ident(_))
            && ts[i - 1].line == ts[i].line
    };
    let mut out = Vec::with_capacity(after.len());
    let (mut i, mut j) = (0, 0);
    let mut moved = false;
    while j < after.len() || i < before.len() {
        match (before.get(i), after.get(j)) {
            (Some(b), Some(a)) if same(&b.tok, &a.tok) => {
                if tagged(before, i) != tagged(after, j) {
                    return None;
                }
                out.push(b.clone());
                i += 1;
                j += 1;
            }
            (Some(b), _) if b.tok == Tok::Semi => {
                moved = true;
                i += 1;
            }
            (Some(b), _) if b.tok == Tok::Comma && closer(before.get(i + 1)) => {
                moved = true;
                i += 1;
            }
            (Some(b), Some(a)) if a.tok == Tok::Comma && closer(after.get(j + 1)) => {
                moved = true;
                out.push(Token {
                    tok: Tok::Comma,
                    ..b.clone()
                });
                j += 1;
            }
            _ => return None,
        }
    }
    Some((out, moved))
}

/// Whether `before` and `kept` parse to the same program and diagnostics. The token `value`
/// of both starts the value of a `.von` file, which is read as what a function returns.
fn same_parse(before: Vec<Token>, (kept, moved): (Vec<Token>, bool), value: Option<usize>) -> bool {
    if !moved {
        return true;
    }
    // A `,` before it may be new, so its place finds it.
    let place = value.map(|v| before[v].clone());
    let whole = |mut tokens: Vec<Token>| {
        let found = |p: &Token| {
            tokens
                .iter()
                .position(|t| (t.line, t.col) == (p.line, p.col))
        };
        if let Some((place, v)) = place.as_ref().and_then(|p| Some((p, found(p)?))) {
            let end = tokens.len() - 1;
            let at = |tok| Token {
                tok,
                ..place.clone()
            };
            tokens.insert(end, at(Tok::RBrace));
            let name = Tok::Ident("value".into());
            let head = [
                Tok::Fn,
                name,
                Tok::LParen,
                Tok::RParen,
                Tok::LBrace,
                Tok::Return,
            ];
            tokens.splice(v..v, head.map(at));
        }
        let (program, errors) = parser::parse_accum(tokens);
        let said = (errors.into_iter()).map(|d| (d.line, d.col, d.message));
        (program, said.collect::<Vec<_>>())
    };
    whole(before) == whole(kept)
}

/// Whether the `;` between the token `prev` and the token after the item `at` ends a statement
/// that the next token would otherwise continue: `let x = 1; -2` must not print as
/// `let x = 1 -2`, and `return; f()` must not print as `return f()`.
fn semi_separates(text: &Text, prev: Option<usize>, at: usize) -> bool {
    use Tok::*;
    let next = (at + 1..text.items.len()).find_map(|i| text.tok(i));
    let Some(next) = next else {
        return false;
    };
    let after_return = matches!(prev.and_then(|p| text.tok(p)), Some(Return));
    // A binary operator, a postfix link, a call, a struct literal or a tagged string.
    let continues = parser::binop(next).is_some()
        || matches!(
            next,
            QuestionQuestion
                | Question
                | Dot
                | ColonColon
                | LBracket
                | LParen
                | LBrace
                | Str(_)
                | TemplateStr { .. }
        );
    continues || (after_return && !matches!(next, RBrace | Semi | Eof))
}

/// The role of each ambiguous operator, computed over tokens only.
#[derive(Clone, Copy, Default)]
struct Roles {
    /// A tight `<`/`>` that brackets generic arguments, not a comparison.
    generic_angle: bool,
    unary_minus: bool,
    /// The `*` of a contract's open rule `fn *(..)`, tight after: it lexes as multiply.
    open_rule_star: bool,
    /// The bracket of an index or of arguments, tight after the value it is for.
    attached: bool,
}

/// Whether `t` can end a type, so a tight `>`/`>>` after it can close a generic
/// list: a name, a generic close, a const-generic size, a Unit-return function
/// type's `)`, or a record type's `}`. `self` ends `Key<self>`.
fn is_type_end(t: Option<&Tok>) -> bool {
    matches!(
        t,
        Some(
            Tok::Ident(_)
                | Tok::Vself
                | Tok::Gt
                | Tok::Shr
                | Tok::Int(_)
                | Tok::RParen
                | Tok::RBrace
        )
    )
}

/// Whether `toks` are the sizes of a constant argument list, then its `>`.
fn sizes_close<'a>(toks: impl Iterator<Item = &'a Tok>) -> bool {
    let mut after = (toks.skip_while(|t| matches!(t, Tok::Int(_) | Tok::Comma))).peekable();
    matches!(after.peek(), Some(Tok::Gt))
}

/// Whether `toks` start with a tuple: a `(` with a comma of its own before its `)`.
/// No expression compares one, so after a `<` it is a type.
fn tuple_opens<'a>(toks: impl Iterator<Item = &'a Tok>) -> bool {
    let mut depth = 0;
    for t in toks {
        match t {
            Tok::LParen | Tok::LBracket | Tok::LBrace => depth += 1,
            Tok::RParen | Tok::RBracket | Tok::RBrace => depth -= 1,
            Tok::Comma if depth == 1 => return true,
            _ => {}
        }
        if depth == 0 {
            return false;
        }
    }
    false
}

/// Whether `t` can end an operand, so an operator after it is binary.
///
/// `}` ends a `match`, `if` or record-literal operand, but also a statement block,
/// after which a `-` would start a statement. The token stream cannot tell them
/// apart; the parser never reads spacing, so this picks the spelling the corpus
/// writes: `} - 1`.
fn is_value_end(t: &Tok) -> bool {
    matches!(
        t,
        Tok::Ident(_)
            | Tok::Int(_)
            | Tok::Byte(_)
            | Tok::Float(_)
            | Tok::Str(_)
            | Tok::TemplateStr { .. }
            | Tok::True
            | Tok::False
            | Tok::Vself
            | Tok::RParen
            | Tok::RBracket
            | Tok::RBrace
            | Tok::Question
    )
}

/// Computes the [`Roles`] of every item, indexed like `items`.
///
/// A generic bracket is tight against its neighbours (`Box<T>`), a comparison is
/// spaced (`a < b`). The source spacing decides; the formatter builds no AST.
fn compute_roles(text: &Text) -> Vec<Roles> {
    let items = &text.items;
    let mut roles = vec![Roles::default(); items.len()];
    // Indices of the tokens, so `prev`/`next` skip comments.
    let toks: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == Kind::Token)
        .map(|(i, _)| i)
        .collect();
    let kind = |idx: usize| -> &Tok { &text.tokens[items[idx].token as usize].tok };
    // Open generic `<` count. A tight `>` closes a generic only while one is open,
    // so `x>0` stays a comparison while `Int64>` closes.
    let mut generic_depth: i32 = 0;
    for k in 0..toks.len() {
        let idx = toks[k];
        let prev = if k > 0 { Some(kind(toks[k - 1])) } else { None };
        let next_idx = toks.get(k + 1).copied();
        let next = next_idx.map(kind);
        match kind(idx) {
            Tok::Lt => {
                // A generic `<` is tight on both sides, and its first argument starts a type:
                // a name, `fn`, `{` or a tuple. No expression follows `<` with `fn` or `{`. A const size
                // is one where the list closes, `Vec<3>`, so `n<10` is a comparison.
                let tight_before = !items[idx].spaced;
                let tight_after = next_idx.map(|n| !items[n].spaced).unwrap_or(false);
                // `impl<T>` opens a generic after a keyword; no comparison follows `impl`.
                let prev_ok = matches!(prev, Some(Tok::Ident(_)) | Some(Tok::Gt) | Some(Tok::Impl));
                let next_ok = matches!(
                    next,
                    Some(Tok::Ident(_) | Tok::Vself | Tok::Fn | Tok::LBrace)
                ) || sizes_close(toks[k + 1..].iter().map(|&i| kind(i)))
                    || matches!(next, Some(Tok::LParen))
                        && tuple_opens(toks[k + 1..].iter().map(|&i| kind(i)));
                if tight_before && tight_after && prev_ok && next_ok {
                    roles[idx].generic_angle = true;
                    generic_depth += 1;
                }
            }
            // A tight run of `>` after a type end closes as many generics, where that many
            // are open; otherwise it is a comparison or a shift. The opener and closer lists
            // must agree, or the count stays raised and a later comparison prints tight.
            tok @ (Tok::Gt | Tok::GtEq | Tok::Shr | Tok::ShrEq) => {
                let closes = 1 + i32::from(matches!(tok, Tok::Shr | Tok::ShrEq));
                let tight_before = !items[idx].spaced;
                if generic_depth >= closes && tight_before && is_type_end(prev) {
                    roles[idx].generic_angle = true;
                    generic_depth -= closes;
                }
            }
            Tok::Minus => {
                if !prev.map(is_value_end).unwrap_or(false) {
                    roles[idx].unary_minus = true;
                }
            }
            // The `*` of `fn *(..)` lexes as multiply; recognize it by position, where no
            // multiply can appear, so it does not print as `fn * (..)`.
            Tok::Star => {
                if matches!(prev, Some(Tok::Fn)) && matches!(next, Some(Tok::LParen)) {
                    roles[idx].open_rule_star = true;
                }
            }
            _ => {}
        }
    }
    // A declaration starts with a word and no value, so a sign after it has one operand:
    // `operator -a => ..`.
    for l in
        (text.laid.iter()).filter(|l| l.form == Form::Item && l.group.called() == "declarations")
    {
        let next = (l.from as usize..text.tokens.len())
            .find(|&t| {
                text.at
                    .get(t)
                    .is_some_and(|&i| text.tok(i as usize).is_some())
            })
            .and_then(|t| text.at.get(t + 1));
        if let Some(&i) = next {
            roles[i as usize].unary_minus |= text.tok(i as usize) == Some(&Tok::Minus);
        }
    }
    // A type the grammar reads settles its brackets, however the source spaces them.
    for l in text
        .laid
        .iter()
        .filter(|l| l.form == Form::List && l.from > 0)
    {
        let is = |t: u32, kinds: fn(&Tok) -> bool| {
            text.tokens.get(t as usize).is_some_and(|t| kinds(&t.tok))
        };
        if is(l.from - 1, |t| matches!(t, Tok::Lt))
            && is(l.to, |t| {
                matches!(t, Tok::Gt | Tok::GtEq | Tok::Shr | Tok::ShrEq)
            })
        {
            for t in [l.from - 1, l.to] {
                roles[text.at[t as usize] as usize].generic_angle = true;
            }
        }
    }
    // An index or the arguments after a value attach to it, whatever token ends the value.
    for l in text.laid.iter().filter(|l| l.form == Form::Link) {
        let i = text.at[l.from as usize] as usize;
        roles[i].attached = matches!(text.tok(i), Some(Tok::LParen | Tok::LBracket));
    }
    roles
}

/// Whether one space goes between same-line tokens `prev` and `next`.
#[allow(clippy::too_many_arguments)]
fn wants_space(
    prev: &Tok,
    next: &Tok,
    prev_generic: bool,
    next_generic: bool,
    prev_unary_minus: bool,
    prev_open_rule_star: bool,
) -> bool {
    use Tok::*;
    if prev_open_rule_star {
        return false;
    }
    if matches!(prev, LParen | LBracket) {
        return false;
    }
    if matches!(next, RParen | RBracket) {
        return false;
    }
    if matches!(prev, Dot | ColonColon | DotDot | DotDotEq)
        || matches!(next, Dot | ColonColon | DotDot | DotDotEq)
    {
        return false;
    }
    if matches!(next, Comma | Semi | Colon | Question) {
        return false;
    }
    // Generic brackets are tight. The space after a generic `>` follows the rules
    // below, so `Box<T> =` never fuses to `>=`.
    if matches!(next, Lt | Gt | GtEq | Shr | ShrEq) && next_generic {
        return false;
    }
    if matches!(prev, Lt) && prev_generic {
        return false;
    }
    // A call or index attaches: `foo(`, `arr[`, `self[`, `x?(`, `id<T>(`, `fn(`.
    if matches!(next, LParen | LBracket)
        && (matches!(prev, Ident(_) | Vself | RParen | RBracket | Question | Fn)
            || (matches!(prev, Gt | Shr) && prev_generic))
    {
        return false;
    }
    if matches!(prev, LBrace) && matches!(next, RBrace) {
        return false;
    }
    if matches!(prev, Minus) && prev_unary_minus {
        return false;
    }
    if matches!(prev, Bang) {
        return false;
    }
    if matches!(prev, Tilde | At) {
        return false;
    }
    // Everything else gets one space.
    true
}

fn print(text: &Text, style: &Style) -> String {
    let n = text.items.len();
    if n == 0 {
        return String::new();
    }
    let roles = compute_roles(text);
    // Whether a space goes before an item on the line of the one before it, whether a `;`
    // goes, and whether an item is in the `<..>` of a type.
    let mut space = vec![true; n];
    let mut dropped = vec![false; n];
    let mut angled = vec![false; n];
    let mut open = 0i32;
    let mut prev: Option<usize> = None;
    for i in 0..n {
        let Some(t) = text.tok(i) else {
            angled[i] = open > 0;
            continue;
        };
        if roles[i].generic_angle {
            open += match t {
                Tok::Lt => 1,
                Tok::Shr | Tok::ShrEq => -2,
                _ => -1,
            };
        }
        angled[i] = open > 0;
        space[i] = false;
        if *t == Tok::Semi && !semi_separates(text, prev, i) {
            dropped[i] = true;
            continue;
        }
        if let Some((p, pt)) = prev.and_then(|p| Some((p, text.tok(p)?))) {
            // A string tight against an identifier is a tagged template (`sql".."`).
            let tagged = matches!(t, Tok::Str(_) | Tok::TemplateStr { .. })
                && !text.items[i].spaced
                && matches!(pt, Tok::Ident(_));
            space[i] = !tagged
                && !roles[i].attached
                && wants_space(
                    pt,
                    t,
                    roles[p].generic_angle,
                    roles[i].generic_angle,
                    roles[p].unary_minus,
                    roles[p].open_rule_star,
                );
        }
        prev = Some(i);
    }
    let lay = layout::layout(text, &space, &dropped, &angled, style);
    let source = text.source;
    let mut out = String::with_capacity(source.len() + source.len() / 8);
    let (level, columns) = match style.tabs {
        true => ("\t", 1),
        false => (" ", style.indent),
    };
    let mut owed = 0u8;
    let mut i = 0;
    while i < n {
        let nl = owed.max(lay.nl[i]);
        if dropped[i] || lay.gone[i] {
            owed = nl;
            i += 1;
            continue;
        }
        owed = 0;
        if nl > 0 && !out.is_empty() {
            out.extend(std::iter::repeat_n('\n', usize::from(nl)));
            let depth = u32::from(lay.depth[i]) * columns;
            out.extend(std::iter::repeat_n(level, depth as usize));
        } else if space[i] && !out.is_empty() {
            out.push(' ');
        }
        let end = lay.held[i].max(i as u32 + 1) as usize;
        out.push_str(&source[text.items[i].from as usize..text.items[end - 1].to as usize]);
        if lay.comma[i] {
            out.push(',');
        }
        i = end;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(s: &str) -> String {
        fmt(s, &Style::default()).expect("should format")
    }

    #[test]
    fn a_theorem_keeps_its_layout() {
        let src = "theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {\n    induction n {\n        Zero => simp(oddSum),\n        Succ(k), ih => simp(oddSum, ih) ring,\n    }\n}\n";
        assert_eq!(f(src), src);
    }

    /// Formats `src` by the rules `json`, twice, which has to give the same text.
    fn by(json: &str, src: &str) -> String {
        let style = Style::of_manifest(&format!("{{\"format\": {json}}}")).expect("the rules");
        let out = fmt(src, &style).expect("should format");
        assert_eq!(fmt(&out, &style).expect("formats again"), out, "{json}");
        out
    }

    const CALL: &str = "fn m() {\n    let total = add(first, second)\n}\n";

    #[test]
    fn a_long_line_breaks_at_its_outermost_list() {
        assert_eq!(
            by(r#"{"lineWidth": 30}"#, CALL),
            "fn m() {\n    let total = add(\n        first,\n        second,\n    )\n}\n"
        );
        assert_eq!(by(r#"{"lineWidth": 40}"#, CALL), CALL);
    }

    #[test]
    fn a_line_break_of_the_author_stays_unless_the_lines_are_fitted() {
        let src = "fn m() {\n    let total = add(\n        first,\n        second,\n    )\n}\n";
        assert_eq!(by("{}", src), src);
        assert_eq!(by(r#"{"lineBreaks": "fit"}"#, src), CALL);
    }

    #[test]
    fn a_header_that_breaks_keeps_its_brace() {
        let src = "fn m() {\n    if first > 1\n        && second > 1 {\n        go()\n    }\n}\n";
        assert_eq!(
            by("{}", src),
            "fn m() {\n    if first > 1\n            && second > 1 {\n        go()\n    }\n}\n"
        );
        assert_eq!(
            by(r#"{"braceOnOwnLine": true}"#, src),
            "fn m() {\n    if first > 1\n        && second > 1\n    {\n        go()\n    }\n}\n"
        );
    }

    #[test]
    fn each_clause_of_a_head_that_breaks_has_its_line() {
        let src = "fn m(a: Int64) -> Int64 where a >= 0 effects clock { return a }\n";
        assert_eq!(by("{}", src), src);
        assert_eq!(
            by(r#"{"lineWidth": 40}"#, src),
            "fn m(a: Int64) -> Int64\n        where a >= 0\n        effects clock {\n    return a\n}\n"
        );
        let tall =
            "fn m(\n    a: Int64,\n) -> Int64 where a >= 0 effects clock {\n    return a\n}\n";
        assert_eq!(by("{}", tall), tall);
        assert_eq!(
            by(
                r#"{"lineWidth": 30}"#,
                "type Port = Int64 where value >= 1 && value < 9\n"
            ),
            "type Port = Int64\n    where value >= 1\n        && value < 9\n"
        );
    }

    #[test]
    fn the_modules_of_an_export_stay_on_its_line() {
        assert_eq!(
            by(
                r#"{"lineWidth": 40}"#,
                "export to \"./a\", \"./b\" fn sum(a: Int64) -> Int64 { return a }\n"
            ),
            "export to \"./a\", \"./b\" fn sum(\n    a: Int64,\n) -> Int64 {\n    return a\n}\n"
        );
    }

    #[test]
    fn a_protocol_lays_out_its_types_and_the_steps_of_a_derive() {
        let src = "protocol Neg {\n    type Output = Self\n    fn neg(self) -> Output\n    operator -a => a.neg()\n}\n";
        assert_eq!(by("{}", src), src);
        let steps = "protocol Same {\n    derive eq {\n        start => true\n        field(same, x, y) => x == y\n        stop if !same\n        apart => false\n    }\n}\n";
        assert_eq!(by("{}", steps), steps);
    }

    #[test]
    fn a_file_closed_to_others_lays_out_its_declarations() {
        let src = "export module to \"./a\"\n\nfn m() {\n    f()\n}\n\nfn n() {\n    f()\n}\n";
        assert_eq!(by("{}", src), src);
    }

    #[test]
    fn a_long_pattern_breaks_at_its_alternatives() {
        assert_eq!(
            by(
                r#"{"lineWidth": 44}"#,
                "fn m(b: UInt8) -> Int64 {\n    return match b {\n        'a' ..= 'z' | 'A' ..= 'Z' | '0' ..= '9' | '_' => 1,\n        _ => 0,\n    }\n}\n"
            ),
            "fn m(b: UInt8) -> Int64 {\n    return match b {\n        'a'..='z'\n            | 'A'..='Z'\n            | '0'..='9'\n            | '_' => 1,\n        _ => 0,\n    }\n}\n"
        );
    }

    #[test]
    fn an_argument_keeps_its_name_beside_it() {
        assert_eq!(
            by(
                r#"{"lineWidth": 30}"#,
                "fn m() {\n    await parallel i in lanes(n) {\n        xs[i] = f(ys[i], to: 1, from: 22)\n    }\n}\n"
            ),
            "fn m() {\n    await parallel i in lanes(n) {\n        xs[i] = f(\n            ys[i],\n            to: 1,\n            from: 22,\n        )\n    }\n}\n"
        );
    }

    #[test]
    fn each_rule_and_the_measure_of_a_loop_has_its_line() {
        assert_eq!(
            by(
                r#"{"lineWidth": 50}"#,
                "fn m() {\n    while lo < hi where inside: 0 <= lo <= hi where hi <= n decreases hi - lo {\n        f()\n    }\n}\n"
            ),
            "fn m() {\n    while lo < hi\n            where inside: 0 <= lo <= hi\n            where hi <= n\n            decreases hi - lo {\n        f()\n    }\n}\n"
        );
    }

    #[test]
    fn a_rule_stays_at_the_brace_of_its_record() {
        assert_eq!(
            by(
                r#"{"lineWidth": 40}"#,
                "type Span = { from: Int64, until: Int64 } where inOrder: from < until\n"
            ),
            "type Span = {\n    from: Int64,\n    until: Int64,\n} where inOrder: from < until\n"
        );
    }

    #[test]
    fn a_rule_behind_a_bound_breaks_under_its_where() {
        assert_eq!(
            by(
                r#"{"lineWidth": 50}"#,
                "fn get<K>(k: K) -> Bool where K: LawfulHash => found: value == first(k) || second(k) {\n    f()\n}\n"
            ),
            "fn get<K>(k: K) -> Bool\n        where K: LawfulHash =>\n            found: value == first(k)\n            || second(k) {\n    f()\n}\n"
        );
    }

    #[test]
    fn a_blank_line_goes_around_tall_declarations_only() {
        let src = "impl Iterate for Ring {\n    fn size(self) -> Int64 { return 1 }\n    fn last(self) -> Int64 { return 2 }\n}\n\nfn m() {\n    f()\n}\n";
        assert_eq!(by("{}", src), src);
    }

    #[test]
    fn the_branches_of_an_if_break_together() {
        assert_eq!(
            by(
                r#"{"lineWidth": 30}"#,
                "fn m() {\n    let x = a + (if b > 1 { c } else { longer + d })\n}\n"
            ),
            "fn m() {\n    let x = a + (if b > 1 {\n        c\n    } else {\n        longer + d\n    })\n}\n"
        );
    }

    #[test]
    fn a_range_and_a_type_parameter_stay_on_one_line() {
        assert_eq!(
            by(
                r#"{"lineWidth": 44}"#,
                "fn m<S: Speaks + Counts>(db: S, query: Query) {\n    f()\n}\n"
            ),
            "fn m<S: Speaks + Counts>(\n    db: S,\n    query: Query,\n) {\n    f()\n}\n"
        );
        let all = by(
            r#"{"lineWidth": 40}"#,
            "fn m() -> Bool {\n    return all(k in xs.length - 1..ys.length, xs[k] == 0)\n}\n",
        );
        assert!(all.contains("k in xs.length - 1..ys.length,\n"), "{all}");
    }

    #[test]
    fn a_project_sets_the_indent_the_comma_and_the_short_bodies() {
        assert_eq!(
            by(
                r#"{"lineWidth": 30, "indent": "tab", "trailingComma": false}"#,
                CALL
            ),
            "fn m() {\n\tlet total = add(\n\t\tfirst,\n\t\tsecond\n\t)\n}\n"
        );
        let one = "fn m() -> Int64 { return 1 }\n";
        assert_eq!(by("{}", one), one);
        assert_eq!(
            by(r#"{"shortBodies": false, "indent": 2}"#, one),
            "fn m() -> Int64 {\n  return 1\n}\n"
        );
    }

    #[test]
    fn a_list_holds_as_many_items_a_line_as_the_project_says() {
        assert_eq!(
            by(
                r#"{"mostPerLine": {"parameters": 1}}"#,
                "fn m(a: Int64, b: Int64) {}\n"
            ),
            "fn m(\n    a: Int64,\n    b: Int64,\n) {}\n"
        );
    }

    #[test]
    fn a_wrong_rule_is_refused_by_name() {
        for (json, says) in [
            (r#"{"indnt": 2}"#, "`format.indnt`"),
            (r#"{"lineWidth": "x"}"#, "`format.lineWidth`"),
            (r#"{"mostPerLine": {"foo": 2}}"#, "`format.mostPerLine.foo`"),
        ] {
            let Err(e) = Style::of_manifest(&format!("{{\"format\": {json}}}")) else {
                panic!("{json} was taken");
            };
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn an_operator_after_a_byte_is_binary() {
        assert_eq!(f("let n = 'a' -b\n"), "let n = 'a' - b\n");
        assert_eq!(
            by(
                r#"{"lineWidth": 32}"#,
                "let word = c >= 'a' && c <= 'z' || c == '_'\n"
            ),
            "let word = c >= 'a' && c <= 'z'\n    || c == '_'\n"
        );
    }

    #[test]
    fn a_skip_comment_keeps_the_statement_under_it() {
        let src = "fn m() {\n    // fmt: skip\n    let grid = [1,  0,\n                0,  1]\n    let b = 1\n}\n";
        assert_eq!(f(src), src);
    }

    #[test]
    fn a_data_file_is_laid_out_as_a_value() {
        let src = "import type { Site } from \"./a\"\n\nSite {origin: \"x\",\n menu: [1,2] }\n";
        assert_eq!(
            f(src),
            "import type { Site } from \"./a\"\n\nSite {\n    origin: \"x\",\n    menu: [1, 2],\n}\n"
        );
    }

    #[test]
    fn drops_semicolons_and_normalizes_spacing() {
        assert_eq!(f("fn main()->Int64{let x=1+2;return x;}"), {
            "fn main() -> Int64 {\n    let x = 1 + 2\n    return x\n}\n"
        });
    }

    #[test]
    fn a_hole_that_moves_with_its_string_formats() {
        assert_eq!(
            f("fn g(x: Int64) -> String {\nlet a =   \"v \\{x}\"\nreturn a\n}\n"),
            "fn g(x: Int64) -> String {\n    let a = \"v \\{x}\"\n    return a\n}\n"
        );
    }

    #[test]
    fn the_invariant_refuses_a_dropped_semicolon_that_joins_two_statements() {
        let lex = |s: &str| lexer::lex(s).expect("lexes");
        let src = lex("fn m() -> Int64 { let x = 1; -2 return x }");
        let joined = lex("fn m() -> Int64 { let x = 1 -2 return x }");
        let kept = kept(&src, &joined).expect("the tokens are the source's less one semicolon");
        assert!(!same_parse(src, kept, None));
    }

    #[test]
    fn keeps_a_semicolon_whose_removal_joins_two_statements() {
        assert_eq!(
            f("fn m() -> Int64 { let x = 1; -2; return x; }"),
            "fn m() -> Int64 {\n    let x = 1;\n    -2\n    return x\n}\n"
        );
        assert_eq!(
            f("fn m() { g(); return; (h)() }"),
            "fn m() {\n    g()\n    return;\n    (h)()\n}\n"
        );
    }

    #[test]
    fn formats_a_parameter_clause() {
        assert_eq!(
            f("fn at(b:Array<Int64>,i:Int64 where value>=0&&value < b.length)->Int64{return b[i]}"),
            "fn at(b: Array<Int64>, i: Int64 where value >= 0 && value < b.length) -> Int64 { return b[i] }
"
        );
    }

    #[test]
    fn formats_an_await_as_a_word_before_its_call() {
        assert_eq!(
            f("fn f()->Result<Int64,String>{let y=await  g(1)?\nreturn Ok(y+await h.k())}"),
            "fn f() -> Result<Int64, String> {\n    let y = await g(1)?\n    return Ok(y + await h.k())\n}\n"
        );
    }

    #[test]
    fn formats_gen_fn_and_generator_imports() {
        assert_eq!(
            f("gen  fn   make(dir:String)->String{return \"x\"}\n"),
            "gen fn make(dir: String) -> String { return \"x\" }\n"
        );
        assert_eq!(
            f("import { t } from i18n(\"./x\")\n"),
            "import { t } from i18n(\"./x\")\n"
        );
    }

    #[test]
    fn formats_namespace_imports() {
        assert_eq!(
            f("import   *   as   api   from   \"./api\"\n"),
            "import * as api from \"./api\"\n"
        );
        assert_eq!(
            f("import * as ui from pages(\"./pages\")\n"),
            "import * as ui from pages(\"./pages\")\n"
        );
    }

    #[test]
    fn indents_by_brace_depth() {
        let src = "fn main() -> Int64 {\nlet x = 1\nreturn x\n}\n";
        assert_eq!(
            f(src),
            "fn main() -> Int64 {\n    let x = 1\n    return x\n}\n"
        );
    }

    #[test]
    fn collapses_blank_lines_and_trims_trailing() {
        let src = "fn a() -> Int64 { return 1 }\n\n\n\nfn b() -> Int64 { return 2 }\n";
        assert_eq!(
            f(src),
            "fn a() -> Int64 { return 1 }\n\nfn b() -> Int64 { return 2 }\n"
        );
    }

    #[test]
    fn lambdas_and_fn_types() {
        assert_eq!(
            f("fn g(f:fn(Int64)->Int64)->Int64{return f(1)}\n"),
            "fn g(f: fn(Int64) -> Int64) -> Int64 { return f(1) }\n"
        );
        // A lambda's arrow is spaced.
        assert_eq!(
            f("fn m()->Int64{let a=g(x ->x*2)  return 0}\n"),
            "fn m() -> Int64 {\n    let a = g(x -> x * 2)\n    return 0\n}\n"
        );
        assert_eq!(
            f("fn m()->Int64{let a=z((x, y) ->x+y)  let b=n(()->7)  return 0}\n"),
            "fn m() -> Int64 {\n    let a = z((x, y) -> x + y)\n    let b = n(() -> 7)\n    return 0\n}\n"
        );
    }

    #[test]
    fn a_generic_argument_that_is_a_function_type() {
        // The argument starts with `fn` and holds `(`, `)` and `->`.
        assert_eq!(
            f("type Many<P, T> = { runs: Array<fn(P) -> T> }\n"),
            "type Many<P, T> = { runs: Array<fn(P) -> T> }\n"
        );
        assert_eq!(
            f("type Maybe<P, T> = { run: Option<fn(P) -> T> }\n"),
            "type Maybe<P, T> = { run: Option<fn(P) -> T> }\n"
        );
        assert_eq!(
            f("let a: Array<fn(Int64)> = x\n"),
            "let a: Array<fn(Int64)> = x\n"
        );
        assert_eq!(
            f("let m: Map<String, fn(Int64) -> Int64> = x\n"),
            "let m: Map<String, fn(Int64) -> Int64> = x\n"
        );
        assert_eq!(
            f("let a: Array<Array<fn(P) -> T>> = x\n"),
            "let a: Array<Array<fn(P) -> T>> = x\n"
        );
    }

    #[test]
    fn a_generic_argument_that_is_a_record_type() {
        // A record type starts with `{` and ends with `}`, neither a name.
        assert_eq!(
            f("let a: Array<{ x: Int64 }> = v\n"),
            "let a: Array<{ x: Int64 }> = v\n"
        );
    }

    #[test]
    fn a_generic_argument_that_is_a_tuple() {
        for kept in [
            "let d = Gpu.open<(Float32, Float16)>() ?? c\n",
            "let a: Array<(Int64, fn(Int64) -> Int64)> = v\n",
            "let a: Option<Array<((A, B), C)>> = v\n",
        ] {
            assert_eq!(f(kept), kept);
        }
        assert_eq!(f("let b = n<(a + 1)\n"), "let b = n < (a + 1)\n");
        assert_eq!(f("let b = n<(g(a, 1))\n"), "let b = n < (g(a, 1))\n");
    }

    #[test]
    fn a_generic_argument_list_of_sizes_alone() {
        assert_eq!(f("let a: Grid<3, 4> = v\n"), "let a: Grid<3, 4> = v\n");
        assert_eq!(f("let b = n<10\n"), "let b = n < 10\n");
    }

    #[test]
    fn an_unclosed_generic_never_tightens_a_later_comparison() {
        // An opener the closer does not match leaves the count raised and tightens
        // the next comparison.
        assert_eq!(
            f("type A = { r: Array<fn(P) -> T> }\nfn m() -> Int64 { if n>0 { return 1 } return 0 }\n"),
            "type A = { r: Array<fn(P) -> T> }\n\nfn m() -> Int64 {\n    if n > 0 { return 1 }\n    return 0\n}\n"
        );
        assert_eq!(
            f("let a: Array<{ x: Int64 }> = v\nlet b = i>0\n"),
            "let a: Array<{ x: Int64 }> = v\nlet b = i > 0\n"
        );
    }

    #[test]
    fn tight_comparisons_re_space() {
        // A tight comparison re-spaces: `x>0` prints `x > 0`, never `x> 0`.
        assert_eq!(f("if x>0 { return a }\n"), "if x > 0 { return a }\n");
        assert_eq!(f("if n<10 { return a }\n"), "if n < 10 { return a }\n");
        assert_eq!(f("let b = i>=0\n"), "let b = i >= 0\n");
        assert_eq!(f("let b = a<=b\n"), "let b = a <= b\n");
        assert_eq!(f("let b = 3>0\n"), "let b = 3 > 0\n");
        assert_eq!(
            f("let m: Map<String, Int64> = x\nlet b = i>0\n"),
            "let m: Map<String, Int64> = x\nlet b = i > 0\n"
        );
    }

    #[test]
    fn bitwise_ops_are_spaced_and_tilde_hugs() {
        assert_eq!(f("let x=a&b\n"), "let x = a & b\n");
        assert_eq!(f("let x=a|b\n"), "let x = a | b\n");
        assert_eq!(f("let x=a^b\n"), "let x = a ^ b\n");
        assert_eq!(f("let x=a<<b\n"), "let x = a << b\n");
        assert_eq!(f("let x=a>>b\n"), "let x = a >> b\n");
        assert_eq!(f("let x = ~ a\n"), "let x = ~a\n");
        for op in ["+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="] {
            assert_eq!(f(&format!("x{op}-1\n")), format!("x {op} -1\n"));
        }
        // The `>` before a `=` close generics where that many are open.
        let grid = "let x: Array<Array<T>>= [[]]\n";
        assert_eq!(f("let x: Array<Array<T>>=[[]]\n"), grid);
        // `= ~a` keeps its space (not `=~`); `& ~a` hugs.
        assert_eq!(f("let x = b & ~a\n"), "let x = b & ~a\n");
        assert_eq!(f("return ~a & b\n"), "return ~a & b\n");
        assert_eq!(f("let b = x&mask==0\n"), "let b = x & mask == 0\n");
    }

    #[test]
    fn a_binary_operator_after_a_block_expression_stays_binary() {
        // `is_value_end` lists `}`, so `-` after a block stays binary like every
        // other operator. The re-lex invariant cannot see this: both spellings lex the
        // same.
        for op in ["-", "+", "*", "/", "%", "==", "<<", "&"] {
            let src = format!("let x = match n {{\n    0 => 1,\n    _ => 2,\n}} {op} 1\n");
            assert_eq!(f(&src), src, "operator `{op}` after a match block");
        }
        // The other two shapes a `}` can end: an `if` expression and a record literal.
        assert_eq!(
            f("let x = if c { 1 } else { 2 } - 1\n"),
            "let x = if c { 1 } else { 2 } - 1\n"
        );
        assert_eq!(
            f("let x = Box { value: 41 }.value - 1\n"),
            "let x = Box { value: 41 }.value - 1\n"
        );
        // A unary minus still hugs, including right after an arm's `=>`.
        assert_eq!(
            f("let x = match n { 0 => -1, _ => a - 1, }\n"),
            "let x = match n {\n    0 => -1,\n    _ => a - 1,\n}\n"
        );
    }

    #[test]
    fn a_record_indents_its_fields_by_brace_depth() {
        let src = "type Rect={\nw:Int64,\nh:Int64,\n}\ntype Shape=Rect|Unit\n";
        assert_eq!(
            f(src),
            "type Rect = {\n    w: Int64,\n    h: Int64,\n}\ntype Shape = Rect | Unit\n"
        );
    }

    #[test]
    fn trailing_comment_one_space_ownline_indented() {
        let src = "fn main() -> Int64 {\nlet x = 1      // note\n// own line\nreturn x\n}\n";
        assert_eq!(
            f(src),
            "fn main() -> Int64 {\n    let x = 1 // note\n    // own line\n    return x\n}\n"
        );
    }

    #[test]
    fn detaching_blank_after_doc_is_preserved() {
        // A blank line after a `///` detaches the doc; fmt keeps it, collapsed to one.
        assert_eq!(
            f("/// header\n\n\nfn main() -> Int64 { return 0 }\n"),
            "/// header\n\nfn main() -> Int64 { return 0 }\n"
        );
    }

    #[test]
    fn multiline_string_internal_newlines_preserved() {
        let src = "fn f() -> Int64 {\nlet b = \"a\nc\"\nreturn 0\n}\n";
        assert_eq!(
            f(src),
            "fn f() -> Int64 {\n    let b = \"a\nc\"\n    return 0\n}\n"
        );
    }

    #[test]
    fn vyrn_code_quote_survives_formatting() {
        // A `vyrn"..."` code quote is a tagged template: the tag stays tight and the
        // raw text, holes included, is kept.
        assert_eq!(
            f("let c = vyrn\"fn f() { \\{x} }\"\n"),
            "let c = vyrn\"fn f() { \\{x} }\"\n"
        );
        // A `"""..."""` skeleton round-trips byte for byte; only indentation moves.
        let src = "fn g() -> Int64 {\nlet c = vyrn\"\"\"fn f() -> String {\n  return \"hi\"\n}\"\"\"\nreturn 0\n}\n";
        let out = f(src);
        assert!(out.contains("vyrn\"\"\"fn f() -> String {\n  return \"hi\"\n}\"\"\""));
        assert_eq!(f(&out), out);
    }

    #[test]
    fn record_braces_get_inner_spaces() {
        assert_eq!(f("let n = Box{value: 41}\n"), "let n = Box { value: 41 }\n");
    }

    #[test]
    fn an_index_is_tight_after_any_value() {
        for line in ["let c = \"abc\"[Int64(b) - 7]\n", "let d = open[0].2[1]\n"] {
            assert_eq!(f(line), line);
        }
        let fit = Style {
            breaks: Breaks::Fit,
            width: 20,
            ..Style::default()
        };
        let broken = "let c = \"abc\"[\n    Int64(b) - 7\n]\n";
        assert_eq!(
            fmt("let c = \"abc\"[Int64(b) - 7]\n", &fit).ok().as_deref(),
            Some(broken)
        );
    }

    #[test]
    fn method_chains_and_calls_tight() {
        assert_eq!(f("print( t . values [ i ] )\n"), "print(t.values[i])\n");
    }

    #[test]
    fn idempotent_on_messy_input() {
        let src = "fn  main( )->Int64{let  x=1+2*3;return x}\n";
        let once = f(src);
        let twice = f(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn an_export_to_list_formats_to_the_canonical_form() {
        assert_eq!(
            f("export   to  \"./a\" ,\"./b\"   fn f() -> Int64 { return 1 }\n"),
            "export to \"./a\", \"./b\" fn f() -> Int64 { return 1 }\n"
        );
    }

    #[test]
    fn contract_declarations_round_trip() {
        // `fn *(..)`'s `*` lexes as a multiply and would otherwise print spaced.
        let src = "export contract Page {\n\
                   \x20   /// The page's data.\n\
                   \x20   let data: Query<T>\n\
                   \x20   let head: Head = Head {}\n\
                   \x20   fn load(id: Int64) -> String\n\
                   \x20   fn *(input: String) -> String\n\
                   }\n";
        assert_eq!(f(src), src);
    }

    #[test]
    fn a_messy_contract_formats_to_the_canonical_form() {
        // The printer never splits lines; spacing and the open rule's `*` normalize.
        assert_eq!(
            f("contract P{fn * ( a : String )->String}\n"),
            "contract P { fn *(a: String) -> String }\n"
        );
    }
}
