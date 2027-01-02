//! Finds the `if`s that compare one value with constants, three branches or more, and
//! writes the `match` that says the same.
//!
//! [`find`] reads tokens, so it knows no type: a chain over a type that a `match` takes
//! no constants of is found too, and who offers the rewrite checks it first.

use crate::ast::{Literal, Values};
use crate::hash::QuickSet;
use crate::lexer::{self, Tok, Token, TrivKind};
use crate::recognizer::{file, Cx, Event, Kind};
use std::ops::Range;

/// The fewest branches that make a chain.
const BRANCHES: usize = 3;

/// An `if` chain over one value, or a run of `if`s over it that each leave.
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    /// The line of each `if` of the chain, the first its start.
    pub lines: Vec<usize>,
    /// The column of the first `if`.
    pub col: usize,
    /// The value as source spells it.
    pub subject: String,
    /// The bytes of the source that [`Chain::text`] stands for.
    pub span: Range<usize>,
    pub text: String,
}

/// A branch whose condition holds for constants alone.
struct Branch {
    /// The token of its `if`, and those of its braces.
    at: usize,
    open: usize,
    close: usize,
    pattern: String,
}

/// What runs where no branch does.
enum Rest {
    Nothing,
    /// The braces of an `else`.
    Else(usize, usize),
    /// The tokens of an `if` that tests something else, to the end of its chain.
    If(usize, usize),
    /// The tokens of the value of the `return` after the last branch.
    Return(usize, usize),
}

struct Reader<'s> {
    src: &'s str,
    toks: Vec<Token>,
    spans: Vec<Range<usize>>,
    comments: Vec<Range<usize>>,
    /// The `if`s that are values.
    values: QuickSet<usize>,
}

/// The chains of `src`, in order; one may stand inside a branch of another. Text that does
/// not lex or parse has none.
pub fn find(src: &str) -> Vec<Chain> {
    let Ok(scan) = lexer::scan(src) else {
        return Vec::new();
    };
    let (comments, tokens): (Vec<_>, Vec<_>) =
        (scan.items.iter()).partition(|i| matches!(i.kind, TrivKind::Comment));
    let comments = comments.into_iter().map(|i| i.span.clone()).collect();
    let spans = tokens.into_iter().map(|i| i.span.clone()).collect();
    let toks = lexer::tokens(scan);
    let answers = QuickSet::default();
    let run = file(&toks, Cx::plain(&answers));
    if !run.errors.is_empty() {
        return Vec::new();
    }
    let value = |e: &Event| match e {
        Event::Open(Kind::Expr, i) if toks[*i as usize].tok == Tok::If => Some(*i as usize),
        _ => None,
    };
    let values = run.events.iter().filter_map(value).collect();
    let r = Reader {
        src,
        toks,
        spans,
        comments,
        values,
    };
    let mut taken = QuickSet::default();
    let mut out = Vec::new();
    for i in 0..r.toks.len() {
        // There is no `else match`.
        let after_else = i > 0 && r.toks[i - 1].tok == Tok::Else;
        if r.toks[i].tok == Tok::If && !after_else && !taken.contains(&i) {
            if let Some((chain, ifs)) = r.chain(i).filter(|(c, _)| reads(src, c)) {
                taken.extend(ifs);
                out.push(chain);
            }
        }
    }
    out
}

/// Whether `src` still parses with the `match` of `c`: a branch that is a value may hold
/// statements before it, which an arm does not.
fn reads(src: &str, c: &Chain) -> bool {
    let text = [&src[..c.span.start], &c.text, &src[c.span.end..]].concat();
    let answers = QuickSet::default();
    lexer::lex(&text).is_ok_and(|t| file(&t, Cx::plain(&answers)).errors.is_empty())
}

impl Reader<'_> {
    fn tok(&self, i: usize) -> &Tok {
        self.toks.get(i).map_or(&Tok::Eof, |t| &t.tok)
    }

    /// The chain whose first `if` is the token `first`, with its `if`s.
    fn chain(&self, first: usize) -> Option<(Chain, Vec<usize>)> {
        let value = self.values.contains(&first) || !self.starts(first);
        let mut subject: Option<String> = None;
        let mut taken: Vec<Values> = Vec::new();
        let mut branches: Vec<Branch> = Vec::new();
        let mut rest = Rest::Nothing;
        let (mut at, mut chained) = (first, false);
        loop {
            let Some((of, pattern, values, open, close)) =
                (self.branch(at)).filter(|b| subject.as_ref().is_none_or(|s| *s == b.0))
            else {
                if chained {
                    rest = Rest::If(at, self.end(at)?);
                }
                break;
            };
            let other = *self.tok(close + 1) == Tok::Else;
            // In a run of `if`s, one with an `else` starts a chain of its own.
            if other && !chained && !branches.is_empty() {
                break;
            }
            for v in values {
                // An arm no value reaches is refused.
                if taken.iter().any(|t| t.covers(&v)) {
                    return None;
                }
                taken.push(v);
            }
            subject = Some(of);
            branches.push(Branch {
                at,
                open,
                close,
                pattern,
            });
            match (other, self.tok(close + 2)) {
                (true, Tok::If) => (at, chained) = (close + 2, true),
                (true, _) => {
                    rest = Rest::Else(close + 2, self.close(close + 2)?);
                    break;
                }
                (false, _) if chained || value || !self.leaves(open, close) => break,
                (false, _) if *self.tok(close + 1) == Tok::If => at = close + 1,
                (false, _) => break,
            }
        }
        if branches.len() < BRANCHES {
            return None;
        }
        let last = branches.last()?.close;
        if let (Rest::Nothing, Tok::Return, false) = (&rest, self.tok(last + 1), value) {
            if let Some((a, b)) = self.returned(last + 1) {
                rest = Rest::Return(a, b);
            }
        }
        let (span, text) = self.written(&subject?, &branches, rest, value)?;
        let ifs: Vec<usize> = branches.iter().map(|b| b.at).collect();
        let chain = Chain {
            lines: ifs.iter().map(|i| self.toks[*i].line).collect(),
            col: self.toks[first].col,
            subject: self.subject(first)?,
            span,
            text,
        };
        Some((chain, ifs))
    }

    /// The value the `if` at token `at` compares, as source spells it.
    fn subject(&self, at: usize) -> Option<String> {
        self.branch(at).map(|b| b.0)
    }

    /// Whether a statement starts at token `i`, as far as the one before it says.
    fn starts(&self, i: usize) -> bool {
        let Some(p) = i.checked_sub(1) else {
            return true;
        };
        let ends = match &self.toks[p].tok {
            Tok::LBrace | Tok::RBrace | Tok::Semi => return true,
            Tok::Ident(_) | Tok::Int(_) | Tok::Float(_) | Tok::Byte(_) | Tok::Str(_) => true,
            Tok::True | Tok::False | Tok::RParen | Tok::RBracket | Tok::Question => true,
            _ => false,
        };
        ends && self.toks[p].end.0 < self.toks[i].line
    }

    /// The bracket that closes the one at token `open`.
    fn close(&self, open: usize) -> Option<usize> {
        let mut depth = 0usize;
        for (i, t) in self.toks.iter().enumerate().skip(open) {
            match t.tok {
                Tok::LBrace | Tok::LParen | Tok::LBracket => depth += 1,
                Tok::RBrace | Tok::RParen | Tok::RBracket => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The tokens from `from` to before `to` that stand in no bracket opened there.
    fn outside(&self, from: usize, to: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = from;
        while i < to {
            out.push(i);
            i = match self.tok(i) {
                Tok::LBrace | Tok::LParen | Tok::LBracket => self.close(i).unwrap_or(to) + 1,
                _ => i + 1,
            };
        }
        out
    }

    /// The `{` of the `if` at token `at`.
    fn block(&self, at: usize) -> Option<usize> {
        let all = self.outside(at + 1, self.toks.len());
        all.into_iter().find(|i| *self.tok(*i) == Tok::LBrace)
    }

    /// The last token of the whole `if` at `at`, each `else` with it.
    fn end(&self, at: usize) -> Option<usize> {
        let close = self.close(self.block(at)?)?;
        match (self.tok(close + 1), self.tok(close + 2)) {
            (Tok::Else, Tok::If) => self.end(close + 2),
            (Tok::Else, _) => self.close(close + 2),
            _ => Some(close),
        }
    }

    /// Whether the block between two braces has a statement that leaves it.
    fn leaves(&self, open: usize, close: usize) -> bool {
        let leave = |i: &usize| matches!(self.tok(*i), Tok::Return | Tok::Break | Tok::Continue);
        (self.outside(open + 1, close).iter()).any(|i| leave(i) && self.starts(*i))
    }

    /// The tokens of the value of the `return` at `at`, which ends its block.
    fn returned(&self, at: usize) -> Option<(usize, usize)> {
        let all = self.outside(at + 1, self.toks.len());
        let end = all.into_iter().find(|i| *self.tok(*i) == Tok::RBrace)?;
        let end = end - usize::from(*self.tok(end - 1) == Tok::Semi);
        (end > at + 1).then_some((at + 1, end - 1))
    }

    /// What the `if` at token `at` compares, the pattern of the constants it compares it
    /// with, their values and the braces of its block.
    fn branch(&self, at: usize) -> Option<(String, String, Vec<Values>, usize, usize)> {
        let open = self.block(at)?;
        let (from, to) = self.bare(at + 1, open);
        let mut subject = None;
        let (mut texts, mut values) = (Vec::new(), Vec::new());
        for (a, b) in self.split(from, to, &Tok::OrOr) {
            let (a, b) = self.bare(a, b);
            let (of, text, v) = self.test(a, b)?;
            if subject.as_ref().is_some_and(|s| *s != of) {
                return None;
            }
            subject = Some(of);
            texts.push(text);
            values.push(v);
        }
        Some((subject?, texts.join(" | "), values, open, self.close(open)?))
    }

    /// `from..to` without parentheses around the whole.
    fn bare(&self, from: usize, to: usize) -> (usize, usize) {
        match (from < to, self.tok(from)) {
            (true, Tok::LParen) if self.close(from) == Some(to - 1) => self.bare(from + 1, to - 1),
            _ => (from, to),
        }
    }

    /// The parts of `from..to` between the tokens `by`.
    fn split(&self, from: usize, to: usize, by: &Tok) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut start = from;
        for i in self.outside(from, to) {
            if self.tok(i) == by {
                out.push((start, i));
                start = i + 1;
            }
        }
        out.push((start, to));
        out
    }

    /// The value, the pattern and the constants of `x == c`, `c == x` or
    /// `x >= a && x <= b`.
    fn test(&self, from: usize, to: usize) -> Option<(String, String, Values)> {
        match self.split(from, to, &Tok::AndAnd)[..] {
            [(a, b)] => {
                let [l, r] = self.split(a, b, &Tok::EqEq)[..] else {
                    return None;
                };
                let (of, c) = match self.constant(r) {
                    Some(c) => (l, c),
                    None => (r, self.constant(l)?),
                };
                Some((self.place(of)?, c.0, Values::One(c.1)))
            }
            [(a, b), (c, d)] => {
                let [x, lo] = self.split(a, b, &Tok::GtEq)[..] else {
                    return None;
                };
                let (y, hi, dots, past) = match self.split(c, d, &Tok::LtEq)[..] {
                    [y, hi] => (y, hi, "..=", 0),
                    _ => match self.split(c, d, &Tok::Lt)[..] {
                        [y, hi] => (y, hi, "..", 1),
                        _ => return None,
                    },
                };
                let of = self
                    .place(x)
                    .filter(|x| Some(x) == self.place(y).as_ref())?;
                let (lo, hi) = (self.constant(lo)?, self.constant(hi)?);
                let (Literal::Int(a), Literal::Int(b)) = (&lo.1, &hi.1) else {
                    return None;
                };
                let values = Some(Values::range(*a, b - past)).filter(|_| *a <= b - past)?;
                Some((of, format!("{}{dots}{}", lo.0, hi.0), values))
            }
            _ => None,
        }
    }

    /// The constant that `from..to` spells, with its text.
    fn constant(&self, (from, to): (usize, usize)) -> Option<(String, Literal)> {
        let l = match (self.tok(from), to - from) {
            (Tok::Int(n), 1) => Literal::Int((*n as u64).into()),
            (Tok::Byte(b), 1) => Literal::Int((*b).into()),
            (Tok::Str(s), 1) => Literal::Str(s.clone()),
            (Tok::True, 1) => Literal::Bool(true),
            (Tok::False, 1) => Literal::Bool(false),
            (Tok::Minus, 2) => match self.tok(from + 1) {
                Tok::Int(n) => Literal::Int(-i128::from(*n as u64)),
                _ => return None,
            },
            _ => return None,
        };
        Some((self.text(from, to - 1).to_string(), l))
    }

    /// The name, the field or the element that `from..to` reads. A read of one changes
    /// nothing, so a `match` may read it once.
    fn place(&self, (from, to): (usize, usize)) -> Option<String> {
        if !matches!(self.tok(from), Tok::Ident(_) | Tok::Vself) {
            return None;
        }
        let mut i = from + 1;
        while i < to {
            i = match (self.tok(i), self.tok(i + 1)) {
                (Tok::Dot, Tok::Ident(_) | Tok::Int(_)) => i + 2,
                (Tok::LBracket, Tok::Int(_)) if *self.tok(i + 2) == Tok::RBracket => i + 3,
                (Tok::LBracket, _) => {
                    let close = self.close(i)?;
                    self.place((i + 1, close))?;
                    close + 1
                }
                _ => return None,
            };
        }
        (i == to).then(|| self.text(from, to - 1).to_string())
    }

    /// The source from token `a` to token `b`.
    fn text(&self, a: usize, b: usize) -> &str {
        &self.src[self.spans[a].start..self.spans[b].end]
    }

    /// The source from token `a` to token `b`, its lines moved right by `by`. A line that
    /// starts inside a text stays.
    fn moved(&self, a: usize, b: usize, by: usize) -> String {
        let start = self.spans[a].start;
        let inside = |p: usize| self.spans[a..=b].iter().any(|s| s.start < p && p < s.end);
        let mut out = String::new();
        for (i, line) in self.text(a, b).split_inclusive('\n').enumerate() {
            let p = start + (line.as_ptr() as usize - self.text(a, b).as_ptr() as usize);
            if i > 0 && !line.trim().is_empty() && !inside(p) {
                out.push_str(&" ".repeat(by));
            }
            out.push_str(line);
        }
        out
    }

    /// The value of the one `return` that the block between two braces holds.
    fn gives(&self, open: usize, close: usize) -> Option<(usize, usize)> {
        let one = *self.tok(open + 1) == Tok::Return;
        let (a, b) = self.returned(open + 1).filter(|_| one)?;
        let past = b + 1 + usize::from(*self.tok(b + 1) == Tok::Semi);
        (past == close).then_some((a, b))
    }

    /// The bytes the `match` stands for, and its text.
    fn written(
        &self,
        subject: &str,
        branches: &[Branch],
        rest: Rest,
        value: bool,
    ) -> Option<(Range<usize>, String)> {
        let first = branches[0].at;
        let whole: Option<Vec<_>> = match value {
            true => (branches.iter())
                .map(|b| Some((b.open + 1, b.close - 1)))
                .collect(),
            false => (branches.iter())
                .map(|b| self.gives(b.open, b.close))
                .collect(),
        };
        let other = match rest {
            Rest::Else(a, b) if value => Some((a + 1, b - 1)),
            Rest::Else(a, b) => self.gives(a, b),
            Rest::If(a, b) if value => Some((a, b)),
            Rest::Return(a, b) => Some((a, b)),
            _ => None,
        };
        // Arms that are values, where each branch gives one; blocks otherwise.
        let gives = whole.zip(other);
        if value && gives.is_none() {
            return None;
        }
        let line = self.src[..self.spans[first].start]
            .rfind('\n')
            .map_or(0, |n| n + 1);
        let line = &self.src[line..];
        let indent = line.len() - line.trim_start_matches(' ').len();
        let last = branches[branches.len() - 1].close;
        let end = match (&rest, &gives) {
            (Rest::Else(_, b) | Rest::If(_, b), _) => *b,
            (Rest::Return(_, b), Some(_)) => *b,
            _ => last,
        };
        // Each arm: its pattern, the tokens it keeps, how it is written.
        let patterns = branches.iter().map(|b| b.pattern.as_str()).chain(["_"]);
        let mut arms: Vec<(String, Option<(usize, usize)>)> = Vec::new();
        match gives {
            Some((values, other)) => {
                for (p, (a, b)) in patterns.zip(values.into_iter().chain([other])) {
                    arms.push((format!("{p} => {},", self.moved(a, b, 0)), Some((a, b))));
                }
            }
            None => {
                for (p, b) in patterns.zip(branches) {
                    let body = self.moved(b.open, b.close, 4);
                    arms.push((format!("{p} => {body}"), Some((b.open, b.close))));
                }
                let pad = " ".repeat(indent + 4);
                arms.push(match rest {
                    Rest::Else(a, b) => (format!("_ => {}", self.moved(a, b, 4)), Some((a, b))),
                    Rest::If(a, b) => {
                        let body = self.moved(a, b, 8);
                        (format!("_ => {{\n{pad}    {body}\n{pad}}}"), Some((a, b)))
                    }
                    Rest::Nothing | Rest::Return(..) => ("_ => {}".to_string(), None),
                });
            }
        }
        let span = self.spans[first].start..self.spans[end].end;
        let held = |from: usize, to: usize| {
            let held = move |c: &&Range<usize>| from <= c.start && c.end <= to;
            self.comments.iter().filter(held)
        };
        let short = !self.src[span.clone()].contains('\n');
        let gave = value || matches!(other, Some(_)) && arms.iter().all(|a| a.0.ends_with(','));
        let mut out = match gave && !value {
            true => format!("return match {subject} {{"),
            false => format!("match {subject} {{"),
        };
        if short {
            let arms: Vec<&str> = arms.iter().map(|a| a.0.trim_end_matches(',')).collect();
            return Some((span, format!("{out} {} }}", arms.join(", "))));
        }
        let pad = " ".repeat(indent);
        let mut done = span.start;
        for (i, (arm, kept)) in arms.iter().enumerate() {
            // A comment outside what an arm keeps stands above the arm.
            let upto = match arms.get(i + 1) {
                Some((_, Some(_))) => kept.map_or(done, |(_, b)| self.after(b)),
                _ => span.end,
            };
            let (a, b) = kept.map_or((span.end, span.end), |(a, b)| {
                (self.spans[a].start, self.spans[b].end)
            });
            for c in held(done, a).chain(held(b, upto.max(b))) {
                out.push_str(&format!("\n{pad}    {}", &self.src[c.clone()]));
            }
            done = upto.max(b);
            out.push_str(&format!("\n{pad}    {arm}"));
        }
        out.push_str(&format!("\n{pad}}}"));
        Some((span, out))
    }

    /// Where the block that holds token `b` as its last but the brace ends, or the
    /// token's own end.
    fn after(&self, b: usize) -> usize {
        match self.tok(b + 1) {
            Tok::RBrace => self.spans[b + 1].end,
            _ => self.spans[b].end,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` with each chain as its `match`.
    fn rewritten(src: &str) -> String {
        let mut out = src.to_string();
        for c in find(src).into_iter().rev() {
            out.replace_range(c.span, &c.text);
        }
        out
    }

    fn body(src: &str) -> String {
        rewritten(&format!("fn f(x: Int64) -> Int64 {{\n{src}}}\n"))
            .strip_prefix("fn f(x: Int64) -> Int64 {\n")
            .and_then(|s| s.strip_suffix("}\n"))
            .expect("the function stays")
            .to_string()
    }

    #[test]
    fn branches_that_each_return_are_one_value() {
        let src = "    if x == 1 {\n        return 10\n    }\n    if x == 2 || 3 == x {\n        \
                   return 20\n    }\n    if x >= 'a' && x <= 'f' { return 30 }\n    return 0\n";
        let want = "    return match x {\n        1 => 10,\n        2 | 3 => 20,\n        \
                    'a'..='f' => 30,\n        _ => 0,\n    }\n";
        assert_eq!(body(src), want);
    }

    #[test]
    fn a_chain_of_statements_keeps_its_blocks() {
        let src = "    if x == 1 {\n        a()\n    } else if x == 2 {\n        // why\n        \
                   b()\n    } else if x == 3 {\n        c()\n    }\n    return 0\n";
        let want = "    match x {\n        1 => {\n            a()\n        }\n        2 => {\n            \
                    // why\n            b()\n        }\n        3 => {\n            c()\n        }\n        \
                    _ => {}\n    }\n    return 0\n";
        assert_eq!(body(src), want);
    }

    #[test]
    fn a_value_on_one_line_stays_on_it() {
        let src =
            "    let y = if x == 1 { 4 } else if x == 2 { 5 } else if x == 3 { 6 } else { 7 }\n";
        assert_eq!(
            body(src),
            "    let y = match x { 1 => 4, 2 => 5, 3 => 6, _ => 7 }\n"
        );
    }

    #[test]
    fn a_last_test_of_something_else_is_the_rest() {
        let src = "    if x == 1 {\n        a()\n    } else if x == 2 {\n        b()\n    } else if x == 3 {\n        \
                   c()\n    } else if y {\n        d()\n    }\n";
        let got = body(src);
        assert!(got.ends_with("        _ => {\n            if y {\n                d()\n            }\n        }\n    }\n"), "{got}");
    }

    #[test]
    fn a_comment_stands_above_its_arm() {
        let src = "    // first\n    if x == 1 { return 1 } // one\n    // two\n    if x == 2 { return 2 }\n    \
                   if x == 3 {\n        return 3 // three\n    }\n    return 0\n";
        let want = "    // first\n    return match x {\n        1 => 1,\n        // one\n        // two\n        2 => 2,\n        \
                    // three\n        3 => 3,\n        _ => 0,\n    }\n";
        assert_eq!(body(src), want);
    }

    #[test]
    fn what_a_match_would_not_say_is_no_chain() {
        for src in [
            // Two branches.
            "    if x == 1 { return 1 }\n    if x == 2 { return 2 }\n    return 0\n",
            // A branch that goes on to the next test.
            "    if x == 1 { a() }\n    if x == 2 { b() }\n    if x == 3 { c() }\n",
            // Two values.
            "    if x == 1 { return 1 }\n    if y == 2 { return 2 }\n    if x == 3 { return 3 }\n",
            // A value tested twice, a call, a float.
            "    if x == 1 { return 1 }\n    if x == 1 { return 2 }\n    if x == 3 { return 3 }\n",
            "    if g() == 1 { return 1 }\n    if g() == 2 { return 2 }\n    if g() == 3 { return 3 }\n",
            // Statements before a branch's value.
            "    let y = if x == 1 { let a = 4 a } else if x == 2 { 5 } else if x == 3 { 6 } else { 7 }\n",
            "    if x == 1.0 { return 1 }\n    if x == 2.0 { return 2 }\n    if x == 3.0 { return 3 }\n",
        ] {
            assert_eq!(body(src), src);
        }
    }
}
