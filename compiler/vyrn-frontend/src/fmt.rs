//! The canonical formatter: one style, no options.
//!
//! The printer reads [`crate::lexer::lex_with_trivia`] and decides only the whitespace
//! between raw token texts, so a literal is reproduced byte for byte. Safety
//! invariant: the output's tokens are the input's on the same lines, less some
//! `;`, and the parse is the same without those `;`; or [`fmt`] returns an error
//! and the caller leaves the file untouched.
//!
//! Line structure is the author's: the printer never joins or splits lines. It
//! sets indentation, intra-line spacing ([`wants_space`]), drops each semicolon
//! [`semi_separates`] does not keep, collapses blank-line runs to one and ends
//! the file with one newline.

use crate::diagnostics::Diagnostic;
use crate::lexer::{self, Tok, Token, Triv, TrivKind};
use crate::parser;
use crate::rules::refuse;

/// Whether [`fmt`] formats the file `path`. It lexes Vyrn: another grammar, such as
/// a generator input's, would gain spaces inside every tag and sentence.
pub fn formats(path: &str) -> bool {
    path.ends_with(".vyrn") || path.ends_with(".von")
}

/// Formats `source` into its canonical form. The input must lex but need not
/// parse, so format-on-save works on a broken file. Returns a lex error verbatim.
pub fn fmt(source: &str) -> Result<String, Diagnostic> {
    let items = lexer::lex_with_trivia(source)?;
    let output = print(source, &items);
    // A formatted file prints as itself, so its tokens and its parse are its own.
    if output == source {
        return Ok(output);
    }
    let before = lexer::lex(source)?;
    let after = lexer::lex(&output)?;
    match kept(&before, &after).is_some_and(|kept| same_parse(before, kept)) {
        true => Ok(output),
        false => Err(refuse!("fmt", 0, 0, FormatterInvariant)),
    }
}

/// The tokens of `before` that `after` keeps, at `before`'s positions, or
/// `None` when `after` is not `before` less some `;`, token for token, with two
/// tokens on one line in `after` exactly when they are in `before`. An
/// interpolation hole's column moves with its string, so it is not compared.
fn kept(before: &[Token], after: &[Token]) -> Option<Vec<Token>> {
    let same = |a: &Tok, b: &Tok| match (a, b) {
        (Tok::TemplateStr { parts: p, exprs: e }, Tok::TemplateStr { parts: q, exprs: f }) => {
            p == q && e.len() == f.len() && e.iter().zip(f).all(|(x, y)| x.src == y.src)
        }
        _ => a == b,
    };
    let mut rest = after.iter().peekable();
    let mut out = Vec::with_capacity(after.len());
    // The lines of the last kept token in `before` and in `after`.
    let mut last: Option<(usize, usize)> = None;
    for b in before {
        match rest.peek() {
            Some(a) if same(&b.tok, &a.tok) => {
                // `Eof` follows the newline the printer ends the file with.
                let joined = last.is_some_and(|(bl, al)| (bl == b.line) != (al == a.line));
                if joined && b.tok != Tok::Eof {
                    return None;
                }
                last = Some((b.line, a.line));
                out.push(b.clone());
                rest.next();
            }
            _ if b.tok == Tok::Semi => {}
            _ => return None,
        }
    }
    rest.next().is_none().then_some(out)
}

/// Whether `before` and `kept`, which is `before` less some `;`, parse to the same
/// program and diagnostics. With none left out they are the same tokens.
fn same_parse(before: Vec<Token>, kept: Vec<Token>) -> bool {
    if kept.len() == before.len() {
        return true;
    }
    let (p, e) = parser::parse_accum(before);
    let (q, f) = parser::parse_accum(kept);
    let said = |e: &[Diagnostic]| -> Vec<(usize, usize, String)> {
        e.iter()
            .map(|d| (d.line, d.col, d.message.clone()))
            .collect()
    };
    p == q && said(&e) == said(&f)
}

/// Whether the `;` between the token `prev` and the items `rest` ends a statement
/// that the next token would otherwise continue: `let x = 1; -2` must not print as
/// `let x = 1 -2`, and `return; f()` must not print as `return f()`.
fn semi_separates(prev: Option<&Triv>, rest: &[Triv]) -> bool {
    use Tok::*;
    let next = rest.iter().find_map(|it| match &it.kind {
        TrivKind::Tok(t) => Some(t),
        _ => None,
    });
    let Some(next) = next else {
        return false;
    };
    let after_return = matches!(prev.map(|p| &p.kind), Some(TrivKind::Tok(Return)));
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
fn compute_roles(items: &[Triv]) -> Vec<Roles> {
    let mut roles = vec![Roles::default(); items.len()];
    // Indices of the tokens, so `prev`/`next` skip comments.
    let toks: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, t)| matches!(t.kind, TrivKind::Tok(_)))
        .map(|(i, _)| i)
        .collect();
    let kind = |idx: usize| -> &Tok {
        match &items[idx].kind {
            TrivKind::Tok(t) => t,
            _ => unreachable!("toks holds only Tok items"),
        }
    };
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
                let tight_before = !items[idx].space_before;
                let tight_after = next_idx.map(|n| !items[n].space_before).unwrap_or(false);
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
                let tight_before = !items[idx].space_before;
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

/// How deep the open brackets in `opens` indent a line, in 4-space units.
///
/// A level is a line that opened something still open, not a bracket, so in
/// `take(R {` and `print(match e {` the brace continues the call.
fn open_levels(opens: &[usize]) -> i32 {
    opens.windows(2).filter(|w| w[0] != w[1]).count() as i32 + i32::from(!opens.is_empty())
}

/// Indentation, in 4-space units, of a line whose first token is `first`. A
/// leading closer dedents.
fn indent_level(opens: &[usize], first: Option<&Tok>) -> usize {
    let d = open_levels(opens);
    let d = match first {
        Some(Tok::RParen | Tok::RBracket | Tok::RBrace) => d - 1,
        _ => d,
    };
    d.max(0) as usize
}

/// Pushes an opener with its source line, or pops on a closer.
fn bump_depth(opens: &mut Vec<usize>, tok: &Tok, line: usize) {
    match tok {
        Tok::LParen | Tok::LBracket | Tok::LBrace => opens.push(line),
        Tok::RParen | Tok::RBracket | Tok::RBrace => {
            opens.pop();
        }
        _ => {}
    }
}

fn print(source: &str, items: &[Triv]) -> String {
    let roles = compute_roles(items);
    let mut out = String::new();
    // The source line of each open bracket.
    let mut opens: Vec<usize> = Vec::new();
    // The last emitted token; comments and dropped semicolons do not update it.
    let mut prev_tok: Option<usize> = None;
    let mut prev_end_line: Option<usize> = None;

    for (idx, it) in items.iter().enumerate() {
        let tok = match &it.kind {
            TrivKind::Tok(t) => Some(t),
            _ => None,
        };

        // Drop a semicolon but advance the line cursor, so the next item's blank-line
        // count starts from the semicolon's line.
        if matches!(tok, Some(Tok::Semi))
            && !semi_separates(prev_tok.map(|p| &items[p]), &items[idx + 1..])
        {
            prev_end_line = Some(it.end_line);
            continue;
        }

        let is_doc = matches!(it.kind, TrivKind::Doc(_));
        let is_comment = matches!(it.kind, TrivKind::Comment);

        match prev_end_line {
            None => {
                let indent = if is_comment || is_doc {
                    open_levels(&opens).max(0) as usize
                } else {
                    indent_level(&opens, tok)
                };
                out.push_str(&"    ".repeat(indent));
                out.push_str(it.text(source));
            }
            Some(prev_line) => {
                let gap = it.start_line.saturating_sub(prev_line);
                if gap == 0 {
                    if is_comment || is_doc {
                        // Trailing comment: one space before it.
                        out.push(' ');
                        out.push_str(it.text(source));
                    } else {
                        let t = tok.expect("non-comment item is a token");
                        let sp = match prev_tok {
                            Some(p) => {
                                let pt = match &items[p].kind {
                                    TrivKind::Tok(x) => x,
                                    _ => unreachable!(),
                                };
                                // A string tight against an identifier is a tagged template
                                // (`sql".."`) and stays tight.
                                if matches!(t, Tok::Str(_) | Tok::TemplateStr { .. })
                                    && !it.space_before
                                    && matches!(pt, Tok::Ident(_))
                                {
                                    false
                                } else {
                                    wants_space(
                                        pt,
                                        t,
                                        roles[p].generic_angle,
                                        roles[idx].generic_angle,
                                        roles[p].unary_minus,
                                        roles[p].open_rule_star,
                                    )
                                }
                            }
                            None => false,
                        };
                        if sp {
                            out.push(' ');
                        }
                        out.push_str(it.text(source));
                    }
                } else {
                    // Collapse blank-line runs to one, but keep one: a blank line after a `///`
                    // block detaches the doc, which hover and `schemaOf(T).doc` observe.
                    let newlines = gap.min(2);
                    for _ in 0..newlines {
                        out.push('\n');
                    }
                    let indent = if is_comment || is_doc {
                        open_levels(&opens).max(0) as usize
                    } else {
                        indent_level(&opens, tok)
                    };
                    out.push_str(&"    ".repeat(indent));
                    out.push_str(it.text(source));
                }
            }
        }

        if let Some(t) = tok {
            bump_depth(&mut opens, t, it.start_line);
            prev_tok = Some(idx);
        }
        prev_end_line = Some(it.end_line);
    }

    // Newlines go only before an item, so there is no trailing blank line.
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(s: &str) -> String {
        fmt(s).expect("should format")
    }

    #[test]
    fn a_theorem_keeps_its_layout() {
        let src = "theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {\n    induction n {\n        Zero => simp(oddSum),\n        Succ(k), ih => simp(oddSum, ih) ring,\n    }\n}\n";
        assert_eq!(f(src), src);
    }

    #[test]
    fn drops_semicolons_and_normalizes_spacing() {
        assert_eq!(f("fn main()->Int64{let x=1+2;return x;}"), {
            "fn main() -> Int64 { let x = 1 + 2 return x }\n"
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
        assert!(!same_parse(src, kept));
    }

    #[test]
    fn keeps_a_semicolon_whose_removal_joins_two_statements() {
        assert_eq!(
            f("fn m() -> Int64 { let x = 1; -2; return x; }"),
            "fn m() -> Int64 { let x = 1; -2 return x }
"
        );
        assert_eq!(
            f("fn m() { g(); return; (h)() }"),
            "fn m() { g() return; (h)() }
"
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
            "fn f() -> Result<Int64, String> { let y = await g(1)?\n    return Ok(y + await h.k()) }\n"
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
            "fn m() -> Int64 { let a = g(x -> x * 2) return 0 }\n"
        );
        assert_eq!(
            f("fn m()->Int64{let a=z((x, y) ->x+y)  let b=n(||7)  return 0}\n"),
            "fn m() -> Int64 { let a = z((x, y) -> x + y) let b = n(|| 7) return 0 }\n"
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
            "type A = { r: Array<fn(P) -> T> }\nfn m() -> Int64 { if n > 0 { return 1 } return 0 }\n"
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
            let src = format!("let x = match n {{ 0 => 1, _ => 2, }} {op} 1\n");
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
            "let x = match n { 0 => -1, _ => a - 1, }\n"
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
