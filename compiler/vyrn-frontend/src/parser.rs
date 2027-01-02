//! The tree builder. [`crate::recognizer`] matches `vyrn.syntax`'s rules over the
//! tokens and records what it matched as [`Event`]s; this module reads a finished
//! run's events into the [`Program`] and states the desugars.
//!
//! The grammar states shape only, so meaning lives here. The builder reads what a
//! rule matched and never decides what a token means: a token it asks about is one
//! the recognizer consumed. Each function here is total over what the grammar lets
//! through, so a mismatch is a defect in this file or in the grammar, and it panics.
//! The checks of a tree a recognizer rule needs ([`store_shape`], [`await_marks`],
//! [`push_has_place`], [`inline_where_outside_record`], [`ref_let_parts`]) are stated
//! here, and the recognizer raises their refusals as the rule closes.

use crate::ast::*;
use crate::diagnostics::Diagnostic;
use crate::lexer::{Hole, Spelling, Tok, Token};
use crate::patterns::{self, Pat, Written};
use crate::recognizer::{self, Cx, Event, HoleRun, Kind, Run, View};
use crate::rules::{rule, Rule};
use crate::vector;
use std::collections::HashSet;

/// Whether `name` in a contract member's type is an implicit type parameter:
/// one uppercase ASCII letter, optionally followed by digits (`T`,
/// `T1`). The narrow rule keeps a typo such as `Haed` a named type the checker
/// must resolve. `std/generator/contract:isTypeParam` states the same rule in Vyrn.
pub fn is_member_type_param(name: &str) -> bool {
    let mut cs = name.chars();
    match cs.next() {
        Some(c) if c.is_ascii_uppercase() => cs.all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// Rewrites every `Named(n)` in `ty` that [`is_member_type_param`] accepts into
/// a [`Type::Param`].
fn mark_member_type_params(ty: &mut Type) {
    crate::types::walk_type_mut(ty, &mut |t| {
        if let Type::Named(n) = t {
            if is_member_type_param(n) {
                *t = Type::Param(std::mem::take(n));
            }
        }
    });
}

/// Records which parameter of the impl's type `ty` each of the impl's `tps`
/// stands for ([`TypeParam::of`]).
fn stand_for(tps: &mut [TypeParam], ty: &Type) {
    let Type::App(_, args) = ty else { return };
    for tp in tps {
        tp.of = args.iter().position(|a| match a {
            Arg::Type(Type::Param(n) | Type::Named(n)) => *n == tp.name,
            Arg::Const(n) => n.as_param().is_some_and(|p| *p == tp.name),
            _ => false,
        });
    }
}

/// Parses the grammar alone: no prelude, no module-declared method names, no
/// `impl` flattening. [`crate::prelude::type_decls`] parses `prelude.vyrn` through
/// this, because the prelude is what [`parse_accum`] adds.
pub(crate) fn parse_bare(mut tokens: Vec<Token>) -> (Program, Vec<Diagnostic>) {
    let answers = HashSet::new();
    let mut run = recognizer::file(&tokens, Cx::plain(&answers));
    let (program, _) = build(&mut tokens, &mut run, &answers, false);
    (program, run.errors)
}

/// Parses a token stream into a [`Program`], returning the first parse error.
/// [`parse_accum`] returns all of them.
pub fn parse(tokens: Vec<Token>) -> Result<Program, Diagnostic> {
    let (program, errors) = parse_accum(tokens);
    match errors.into_iter().next() {
        Some(d) => Err(d),
        None => Ok(program),
    }
}

/// Parses a token stream, recovering past bad top-level declarations so every
/// parse error is reported in one pass.
///
/// A failed declaration records its diagnostic and the cursor skips to the next
/// top-level starter. The `Program` holds the declarations that parsed; a caller
/// should not run later checks when the error list is non-empty.
pub fn parse_accum(tokens: Vec<Token>) -> (Program, Vec<Diagnostic>) {
    let (program, errors, _) = parse_with(tokens, false, false);
    (program, errors)
}

/// [`parse_accum`] for an imported module: its `test` and `bench` blocks are
/// skipped unparsed and left out of the program. With `skim`, the body of each
/// function and impl member is left unparsed too, in an empty block, but a
/// projection's and those of an impl the recognizer reads whole; and
/// [`Skimmed::braces`] says where it stands; [`body`] parses its text.
pub fn parse_imported(tokens: Vec<Token>, skim: bool) -> (Program, Vec<Diagnostic>, Skimmed) {
    parse_with(tokens, true, skim)
}

/// The function bodies a skimming [`parse_imported`] left unparsed.
pub struct Skimmed {
    /// The module's tokens. The tree holds the payloads of those it read, and a
    /// skimmed body's stay as the lexer wrote them.
    tokens: Vec<Token>,
    /// Each skimmed function's body, as a range of `tokens`, by the line and
    /// column of the function's name.
    bodies: Vec<SkimmedBody>,
    /// The method-form names the module answers to, which a body's parse reads.
    answers: HashSet<String>,
}

impl Skimmed {
    /// The tokens of `f`'s skimmed body, or `None` when the parse did not skim
    /// it.
    pub fn tokens(&self, f: &Function) -> Option<&[Token]> {
        let (_, _, range, _) = self.body(f)?;
        Some(&self.tokens[range.clone()])
    }

    fn body(&self, f: &Function) -> Option<&SkimmedBody> {
        self.bodies.iter().find(|(at, ..)| *at == (f.line, f.col))
    }

    /// The line and column of `f`'s skimmed body's braces, or `None` when the
    /// parse did not skim it.
    pub fn braces(&self, f: &Function) -> Option<((usize, usize), (usize, usize))> {
        let (open, close) = (self.tokens(f)?.first()?, self.tokens(f)?.last()?);
        Some(((open.line, open.col), (close.line, close.col)))
    }

    /// The line and column of the last `}` of `f`'s declaration: of its proof
    /// block where one follows its body, otherwise of its body. `None` when
    /// the parse did not skim the body.
    pub fn end(&self, f: &Function) -> Option<(usize, usize)> {
        let (_, _, body, _) = self.body(f)?;
        let after = &self.tokens[body.end..];
        let proof = matches!(after, [w, b, ..] if b.tok == Tok::LBrace
            && matches!(&w.tok, Tok::Ident(w) if w == "proof"));
        let mut depth = 0usize;
        let close = after.iter().skip(1).find(|t| {
            match t.tok {
                Tok::LBrace => depth += 1,
                Tok::RBrace => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        });
        let last = match proof {
            true => close?,
            false => self.tokens[body.clone()].last()?,
        };
        Some((last.line, last.col))
    }

    /// The line and column of the first token of `f`'s declaration, its first
    /// doc line or its `export` included, or `None` when the parse did not
    /// skim its body.
    pub fn start(&self, f: &Function) -> Option<(usize, usize)> {
        Some(self.body(f)?.1)
    }

    /// The line and column of the `impl` and of the `{` of the impl block
    /// that declares `f`, whose declaration reads only after that head;
    /// `None` for a top-level function or one the parse did not skim.
    pub fn head(&self, f: &Function) -> Option<((usize, usize), (usize, usize))> {
        self.body(f)?.3
    }

    /// Every identifier a skimmed body spells, and `.f` for each function `f`
    /// of a language type's `impl` ([`crate::prelude::TYPE_HOME_FNS`]) it calls after a `.`, as a
    /// dot call or a `T.f` call does. A field of its name (`bd.fold`) is no
    /// call, so it is no `.f`. Where the receiver's spelling fixes its type `T`
    /// and `T`'s own `impl` declares `f`, it is `T.f`: `T` itself, and `self`
    /// in an `impl` of `T`.
    pub fn idents(&self) -> HashSet<String> {
        let home_fn = |s: &str| (crate::prelude::TYPE_HOME_FNS.iter()).any(|(_, f)| *f == s);
        let mut out = HashSet::new();
        let mut buf = String::new();
        for (_, _, range, head) in &self.bodies {
            let tokens = &self.tokens[range.clone()];
            let of = std::cell::OnceCell::new();
            for (i, t) in tokens.iter().enumerate() {
                let Tok::Ident(s) = &t.tok else { continue };
                let before = |n: usize| i.checked_sub(n).map(|j| &tokens[j].tok);
                let call =
                    (tokens.get(i + 1)).is_some_and(|n| matches!(n.tok, Tok::LParen | Tok::Lt));
                if before(1) == Some(&Tok::Dot) && call && home_fn(s) {
                    let ty = match before(2) {
                        Some(Tok::Ident(r)) if before(3) != Some(&Tok::Dot) => match &**r {
                            "self" => *of.get_or_init(|| self.impl_of((*head)?)),
                            r => Some(r),
                        },
                        _ => None,
                    };
                    let rows = crate::prelude::TYPE_HOME_FNS;
                    buf.clear();
                    buf.push_str(ty.filter(|t| rows.contains(&(*t, &**s))).unwrap_or(""));
                    buf.push('.');
                    buf.push_str(s);
                    if !out.contains(&buf) {
                        out.insert(buf.clone());
                    }
                }
                if !out.contains(&**s) {
                    out.insert(s.to_string());
                }
            }
        }
        out
    }

    /// The name of the type the impl block of `head` ([`Skimmed::head`]) is
    /// for: the last name outside every `<..>` between its `impl` and its `{`.
    fn impl_of(&self, head: ((usize, usize), (usize, usize))) -> Option<&str> {
        let at = |p: (usize, usize)| self.tokens.partition_point(|t| (t.line, t.col) < p);
        let mut depth = 0i32;
        let mut of = None;
        for t in &self.tokens[at(head.0)..at(head.1)] {
            match &t.tok {
                Tok::Lt => depth += 1,
                Tok::Gt => depth -= 1,
                Tok::Shr => depth -= 2,
                Tok::Ident(s) if depth == 0 => of = Some(&**s),
                _ => {}
            }
        }
        of
    }

    /// The method-form names the module answers to, which [`body`] reads.
    pub fn into_answers(self) -> HashSet<String> {
        self.answers
    }
}

/// Parses `tokens`, the lexing of a skimmed function body from its `{` to its
/// `}` closed by `Eof`, as [`parse_accum`] would have parsed it in its module.
/// `answers` are the module's ([`Skimmed::into_answers`]) and `type_params` the
/// function's.
pub fn body(
    mut tokens: Vec<Token>,
    answers: &HashSet<String>,
    type_params: &[TypeParam],
) -> Result<Block, Vec<Diagnostic>> {
    let scope: Vec<&str> = type_params.iter().map(|tp| tp.name.as_str()).collect();
    let ctor = (type_params.iter()).filter(|tp| tp.kind == crate::ast::Kind::Ctor);
    let ctors: Vec<&str> = ctor.map(|tp| tp.name.as_str()).collect();
    let (events, mut holes) = recognizer::block(&tokens, Cx::plain(answers), &scope, &ctors)?;
    let mut b = Build::take(&mut tokens, &mut holes, &events, answers);
    b.scope(type_params);
    let block = b.block();
    std::mem::take(&mut b.consts).release();
    Ok(block)
}

fn parse_with(
    mut tokens: Vec<Token>,
    imported: bool,
    skim: bool,
) -> (Program, Vec<Diagnostic>, Skimmed) {
    // A declaration can follow its use, so the names a module answers to are known
    // only after one run. A module that answers to a method-form name runs again, and
    // each `recv.m(..)` and the statement desugar around it are decided once.
    let mut answers = HashSet::new();
    let cx = Cx {
        answers: &answers,
        imported,
        skim,
    };
    let mut run = recognizer::file(&tokens, cx);
    answers.extend(std::mem::take(&mut run.answered));
    // A type of the module named `Int` changes no event.
    if (answers.iter()).any(|n| crate::prelude::method_builtin(n).is_some()) {
        let cx = Cx {
            answers: &answers,
            imported,
            skim,
        };
        run = recognizer::file(&tokens, cx);
    }
    // Before `finish`, which takes the tokens' payloads.
    let only = match imported {
        true => test_only_imports(&tokens),
        false => HashSet::new(),
    };
    let (mut program, errors, bodies) = finish(&mut tokens, run, &answers, imported);
    program.imports.retain(|i| !only.contains(&(i.line, i.col)));
    let skimmed = Skimmed {
        bodies,
        answers,
        tokens,
    };
    (program, errors, skimmed)
}

/// Takes what the result clause of `f` says of `f` itself, each part of its `&&` that hands `f`
/// to a call, out of the clause, as the function that answers it ([`crate::ast::claim_name`]).
/// What is left is about the values of a call.
fn claim_of(f: &mut Function) -> Option<Function> {
    let rules = f.ret_clause.as_ref()?;
    let own = crate::ast::owner_of(&f.name);
    let names_it = |e: &Expr| match (e, own) {
        (Expr::Var { name, .. }, None) => *name == *f.name,
        (Expr::Field { expr, field, .. }, Some((ty, member))) => {
            field == member && matches!(&**expr, Expr::Var { name, .. } if name == ty)
        }
        _ => false,
    };
    let about_it = |e: &&Expr| {
        let mut about = false;
        crate::ast::each_expr_in(e, &mut |e| {
            about |= matches!(e, Expr::Call { args, .. } if args.iter().any(names_it));
            !about
        });
        about
    };
    let joined = |parts: Vec<Expr>| {
        (parts.into_iter()).fold(None, |a, b| crate::limits::clause_of(a, Some(b)))
    };
    // A rule keeps its name for what it says of the values.
    let (mut own, mut rest) = (Vec::new(), None);
    for rule in rules.each() {
        let mut parts = Vec::new();
        crate::core::check::split(rule.holds, &mut parts);
        let (about, of_values): (Vec<&Expr>, Vec<&Expr>) = parts.into_iter().partition(about_it);
        own.extend(about);
        let left = joined(of_values.into_iter().cloned().collect());
        let left = left.map(|e| Rules::one(rule.name.map(String::from), e));
        rest = Rules::join(rest, left);
    }
    if let Some(rest) = &mut rest {
        rest.mixed = rules.mixed;
    }
    let line = own.first()?.line();
    // A member is a value by the name it links under.
    fn link(e: &mut Expr, names_it: &dyn Fn(&Expr) -> bool, to: &str) {
        match e {
            Expr::Call { args, .. } => {
                for a in args.iter_mut().filter(|a| names_it(a)) {
                    *a = Expr::var(to, a.line());
                }
            }
            Expr::Binary { lhs, rhs, .. } => {
                link(lhs, names_it, to);
                link(rhs, names_it, to);
            }
            Expr::Unary { expr, .. } => link(expr, names_it, to),
            _ => {}
        }
    }
    let linked = |e: &Expr| {
        let mut e = e.clone();
        link(&mut e, &names_it, &f.name);
        e
    };
    let said = joined(own.iter().copied().cloned().collect())?;
    let said = crate::unparse::claim(&said, &Default::default()).into_boxed_str();
    let claim = Stmt::Return {
        value: joined(own.into_iter().map(linked).collect()),
        line,
        id: Id::NEW,
    };
    f.ret_clause = rest;
    f.claim = Some(said);
    Some(Function {
        type_params: f.type_params.clone(),
        type_bounds: f.type_bounds.clone(),
        line: f.line,
        ..Function::synth(
            crate::ast::claim_name(&f.name),
            Vec::new(),
            Type::Bool,
            vec![claim],
        )
    })
}

/// What a test at `line` marked with `marks` does before its body:
/// `if planning() { planWith(mark) .. return }`, of `std/test`. A mark is an
/// expression, so what it may be is the checker's rule for the argument.
fn plan_of(marks: Vec<Annotation>, line: usize) -> Stmt {
    let call = |name, args, line| Expr::call(name, args, line);
    let mut stmts: Vec<Stmt> = marks
        .into_iter()
        .map(|m| Stmt::expr(call(crate::loader::PLAN_WITH, vec![m.expr], m.line)))
        .collect();
    stmts.push(Stmt::Return {
        value: None,
        line,
        id: Id::NEW,
    });
    Stmt::If {
        id: Id::NEW,
        cond: call(crate::loader::PLANNING, Vec::new(), line),
        then_block: Block { id: Id::NEW, stmts },
        else_block: None,
        line,
    }
}

/// The line and column of each braced `import` of `tokens` whose names only
/// top-level `test` and `bench` blocks spell. An import that nothing spells is
/// not one. [`parse_imported`] drops these, because it drops the blocks.
///
/// The scan counts identifier spellings: a name spelled as a field or a method
/// outside the blocks counts as a use, so a miscount keeps an import and never
/// drops one.
pub fn test_only_imports(tokens: &[Token]) -> HashSet<(usize, usize)> {
    let tok = |i: usize| tokens.get(i).map(|t| &t.tok);
    let (mut tests, mut other) = (HashSet::new(), HashSet::new());
    let mut imports: Vec<((usize, usize), Vec<&str>)> = Vec::new();
    let (mut depth, mut in_test, mut i) = (0usize, false, 0);
    // The names of the annotations before a declaration, which are the declaration's.
    let mut marks: Option<HashSet<&str>> = None;
    while let Some(t) = tokens.get(i) {
        i += 1;
        if depth == 0 {
            let of = match &t.tok {
                Tok::At => {
                    marks.get_or_insert_default();
                    None
                }
                Tok::Ident(w) if w == "test" && matches!(tok(i), Some(Tok::Str(_))) => {
                    Some(&mut tests)
                }
                Tok::Fn | Tok::Type => Some(&mut other),
                _ => None,
            };
            if let Some(of) = of {
                of.extend(marks.take().into_iter().flatten());
            }
        }
        let out = match &mut marks {
            Some(marks) => marks,
            None if in_test && depth > 0 => &mut tests,
            None => &mut other,
        };
        match &t.tok {
            Tok::Import if depth == 0 => {
                let j = i + usize::from(matches!(tok(i), Some(Tok::Type)));
                if !matches!(tok(j), Some(Tok::LBrace)) {
                    continue;
                }
                // `{ a, b as c }`: each name, its alias when it has one.
                let mut names = Vec::new();
                i = j + 1;
                while let Some(Tok::Ident(n)) = tok(i) {
                    match (tok(i + 1), tok(i + 2)) {
                        (Some(Tok::Ident(w)), Some(Tok::Ident(a))) if w == "as" => {
                            names.push(a.as_str());
                            i += 3;
                        }
                        _ => {
                            names.push(n.as_str());
                            i += 1;
                        }
                    }
                    i += usize::from(matches!(tok(i), Some(Tok::Comma)));
                }
                imports.push(((t.line, t.col), names));
            }
            Tok::Ident(w) if depth == 0 && (w == "test" || w == "bench") => {
                in_test = matches!(tok(i), Some(Tok::Str(_)));
            }
            Tok::LBrace => depth += 1,
            Tok::RBrace => {
                depth = depth.saturating_sub(1);
                in_test &= depth > 0;
            }
            Tok::Ident(s) => {
                out.insert(s.as_str());
            }
            Tok::TemplateStr { exprs, .. } => {
                for h in exprs {
                    out.extend(h.src.split(|c: char| !(c.is_alphanumeric() || c == '_')));
                }
            }
            _ => {}
        }
    }
    (imports.into_iter())
        .filter(|(_, names)| !names.is_empty())
        .filter(|(_, names)| {
            names
                .iter()
                .all(|n| tests.contains(n) && !other.contains(n))
        })
        .map(|(at, _)| at)
        .collect()
}

/// [`parse_imported`] of declarations cut from a module that answers to the
/// method-form names `answers` ([`Skimmed::into_answers`]): the module's other
/// declarations, which may not declare those names, read as they read in the
/// whole module. With `skim`, each body [`parse_imported`] would skim is left
/// an empty block.
pub fn parse_answered(
    mut tokens: Vec<Token>,
    answers: &HashSet<String>,
    skim: bool,
) -> (Program, Vec<Diagnostic>) {
    let cx = Cx {
        answers,
        imported: true,
        skim,
    };
    let run = recognizer::file(&tokens, cx);
    let (program, errors, _) = finish(&mut tokens, run, answers, true);
    (program, errors)
}

/// The program a run of `tokens` read, with its errors and the bodies it
/// skimmed: the prelude for a root, each `impl` method flattened, numbered.
fn finish(
    tokens: &mut [Token],
    mut run: recognizer::Run,
    answers: &HashSet<String>,
    imported: bool,
) -> (Program, Vec<Diagnostic>, Vec<SkimmedBody>) {
    let (mut program, bodies) = build(tokens, &mut run, answers, imported);
    let mut errors = run.errors;
    errors.extend(crate::foreign::expand(&mut program));
    // The prelude: the declarations every program gets, stated in `prelude.vyrn`.
    // Only the root's parse carries them, so a linked program holds one copy.
    if !imported {
        program
            .type_decls
            .extend(crate::prelude::type_decls().iter().cloned());
    }
    // Flatten each `impl P for T` method into a mangled top-level function
    // (`types::impl_method_name`); protocol-method calls resolve to these names
    // by the receiver's type. Impls on unsupported targets are left for the
    // checker.
    //
    // Two impls for one (protocol, type constructor) mangle to one name, so only
    // the first is kept; the checker refuses the overlap by name and line. A
    // built-in impl has no bodies to flatten.
    //
    // This runs before the loader renames anything, so the name holds the
    // protocol and type key as the module spelled them. The loader re-mangles
    // from the renamed ones, because the checker mangles the names it sees
    // (`Copy$json$Json$copy`, not `json$Copy$Json$copy`).
    let mut flat = Vec::new();
    let mut seen: HashSet<String> = Default::default();
    for imp in program.impls.iter().filter(|i| !i.is_built_in()) {
        for m in &imp.methods {
            let Some(name) = imp.member(&m.name).filter(|n| !seen.contains(n)) else {
                continue;
            };
            seen.insert(name.clone());
            let mut f = m.clone();
            f.name = name.into();
            flat.push(f);
        }
    }
    program.functions.extend(flat);
    program.number();
    (program, errors, bodies)
}

/// Returns how a binary operator is written, for a diagnostic that quotes one.
///
/// Derived from [`binop`] and `lexer::punct_tok`, so the spelling is stated once.
/// The search over 36 spellings runs only while formatting a message.
pub fn binop_text(op: BinOp) -> &'static str {
    crate::lexer::PUNCT_SPELLINGS
        .iter()
        .find(|s| crate::lexer::punct_tok(s).and_then(|t| binop(&t)) == Some(op))
        .copied()
        .unwrap_or_else(|| unreachable!("every `BinOp` is spelled by one token"))
}

/// The level of a binary operator, loosest first, as the grammar's table has it.
pub fn binop_level(op: BinOp) -> usize {
    crate::lexer::punct_tok(binop_text(op))
        .and_then(|t| crate::recognizer::operator_level(&t))
        .unwrap_or(0)
}

/// Returns how a unary operator is written.
pub fn unop_text(op: UnOp) -> &'static str {
    match op {
        UnOp::Neg => "-",
        UnOp::Not => "!",
        UnOp::BitNot => "~",
    }
}

/// The operator a token spells. The grammar's `climb` table orders them.
pub(crate) fn binop(tok: &Tok) -> Option<BinOp> {
    Some(match tok {
        Tok::OrOr => BinOp::Or,
        Tok::Implies => BinOp::Implies,
        Tok::DotDot => BinOp::Range,
        Tok::AndAnd => BinOp::And,
        Tok::EqEq => BinOp::Eq,
        Tok::NotEq => BinOp::NotEq,
        Tok::TildeMatch => BinOp::Match,
        Tok::Lt => BinOp::Lt,
        Tok::LtEq => BinOp::LtEq,
        Tok::Gt => BinOp::Gt,
        Tok::GtEq => BinOp::GtEq,
        Tok::Pipe => BinOp::BitOr,
        Tok::Caret => BinOp::BitXor,
        Tok::Amp => BinOp::BitAnd,
        Tok::Shl => BinOp::Shl,
        Tok::Shr => BinOp::Shr,
        Tok::Plus => BinOp::Add,
        Tok::Minus => BinOp::Sub,
        Tok::Star => BinOp::Mul,
        Tok::Slash => BinOp::Div,
        Tok::Percent => BinOp::Rem,
        _ => return None,
    })
}

/// The operator a store's token applies: `+` of `a += b`.
pub(crate) fn stored_op(tok: &Tok) -> Option<BinOp> {
    Some(match tok {
        Tok::PlusEq => BinOp::Add,
        Tok::MinusEq => BinOp::Sub,
        Tok::StarEq => BinOp::Mul,
        Tok::SlashEq => BinOp::Div,
        Tok::PercentEq => BinOp::Rem,
        Tok::AmpEq => BinOp::BitAnd,
        Tok::PipeEq => BinOp::BitOr,
        Tok::CaretEq => BinOp::BitXor,
        Tok::ShlEq => BinOp::Shl,
        Tok::ShrEq => BinOp::Shr,
        _ => return None,
    })
}

/// `if let P = e { A } else { B }` as the statement `match e { P => { A },
/// _ => { B } }`, which [`Expr::as_if_let`] reads back.
/// `then` and `els` come with the cases each holds, and `cases` is
/// the count [`patterns::Arms::finish`] adds to.
pub(crate) fn if_let(
    pat: Written,
    scrutinee: Expr,
    (then, in_then): (Block, usize),
    els: (Block, usize),
    line: usize,
    cases: &mut usize,
) -> Stmt {
    let mut arms = patterns::Arms::with_capacity(2);
    arms.push(pat, ArmBody::Block(then), in_then);
    let (arms, nest) = arms.finish(Some(els), line, cases);
    let m = Expr::Match {
        id: Id::NEW,
        stmt_pos: true,
        nest,
        scrutinee: Box::new(scrutinee),
        arms,
        line,
    };
    Stmt::expr(m)
}

/// Whether `tokens` are a separator `join` puts between items (`", "`, `" else "`):
/// punctuation and keywords, no bracket, no name and no literal, which no kind of
/// quote holds alone and no unit of code can open or close.
fn is_separator(tokens: &[Token]) -> bool {
    tokens.iter().all(|t| {
        let (kind, text) = crate::lexer::token_name_and_text(&t.tok);
        match kind {
            "eof" | "keyword" => true,
            "punct" => !matches!(text.as_str(), "(" | ")" | "{" | "}" | "[" | "]"),
            _ => false,
        }
    })
}

/// The text a splice writes after each newline, for a hole that ends `line`:
/// the line's leading whitespace and, when the hole stands in a `//`, `///` or
/// `//!` comment, that prefix and one space ([`crate::gen::gen_code_splice`]).
fn continuation(line: &str) -> String {
    let ws = &line[..line.len() - line.trim_start().len()];
    match comment_start(line) {
        Some(at) => {
            let c = &line[at..];
            let prefix = if c.starts_with("///") || c.starts_with("//!") {
                &c[..3]
            } else {
                &c[..2]
            };
            format!("{ws}{prefix} ")
        }
        None => ws.to_string(),
    }
}

/// The byte offset of the first `//` in `line` outside a string or character
/// literal.
fn comment_start(line: &str) -> Option<usize> {
    let b = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < b.len() {
        match (quote, b[i]) {
            (Some(_), b'\\') => i += 1,
            (Some(q), c) if c == q => quote = None,
            (None, c @ (b'"' | b'\'')) => quote = Some(c),
            (None, b'/') if b.get(i + 1) == Some(&b'/') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Returns the refusal of a `vyrn"..."` code quote at line `line`, column `col`
/// whose parts form no skeleton, or `None`.
///
/// The lexer has dropped a `vyrn"""` quote's closing indentation
/// (`lexer::dedent`). The parts, joined by a NUL for each hole, form the skeleton,
/// and `vyrn.syntax`'s `Quote` reads it once. A NUL of a part is written `\u{0}`,
/// so each raw NUL of the skeleton is a hole. A failure on its first line stands at
/// the literal, unless the quote opened with a newline: `margin` is then the
/// indentation dropped from each line.
pub(crate) fn skeleton_refusal(
    parts: &[String],
    ((line, col), margin): ((usize, usize), Option<usize>),
    answers: &HashSet<String>,
) -> Option<(Rule, (usize, usize))> {
    let parts: Vec<String> = parts.iter().map(|p| p.replace('\0', "\\u{0}")).collect();
    let Ok(tokens) = crate::lexer::lex_quote(&parts.join("\0")) else {
        return Some((Rule::SkeletonUnparsable {}, (line, col)));
    };
    if parts.len() == 1 && is_separator(&tokens) {
        return None;
    }
    let d = recognizer::quote_refusal(&tokens, answers)?;
    // A sentence holds a hole raw in a name and escaped in a found token.
    let detail = d.message.replace('\0', "\\{}").replace("\\0", "\\{}");
    let at = match margin {
        Some(margin) => (line + d.line, margin + d.col),
        None if d.line <= 1 => (line, col),
        None => (line + d.line - 1, d.col),
    };
    Some((rule!(SkeletonDetail, detail), at))
}

/// Returns the root's id and name, the steps from the root to the place the
/// leaf writes into, and the leaf, of the store target `e`: a field or an
/// element of a place (`a`, `a.f`, `a[i]`, `@slot(a, i)`, to any depth). `None`
/// for a target with no address (a call result, a literal) and for a bare name,
/// which is no [`Stmt::Store`].
///
/// Two callers: [`Build::stmt`] for `a[i] = v` (parsed as `@at(a, i)`), and
/// `project.rs` for the place a projection's `atSet` yields.
pub fn store_target(e: &Expr) -> Option<(Id, String, Vec<Step>, Step)> {
    let (id, name, mut base) = place_steps(e)?;
    let leaf = base.pop()?.to_step();
    Some((
        id,
        name.to_string(),
        base.into_iter().map(At::to_step).collect(),
        leaf,
    ))
}

/// Returns the root's id and name of the place `e`, and the steps from the
/// root to `e`, root first. `None` where `e` is no place.
pub fn place_steps(e: &Expr) -> Option<(Id, &str, Vec<At<'_>>)> {
    match e {
        Expr::Var { name, id, .. } => Some((Id::at(id.col()), name, Vec::new())),
        Expr::Field {
            expr,
            field,
            id: at,
            ..
        } => {
            let (id, name, mut path) = place_steps(expr)?;
            path.push(At::Field(field, Id::at(at.col())));
            Some((id, name, path))
        }
        Expr::Call { name, args, .. }
            if (name == crate::project::AT || name == crate::project::ELEM) && args.len() == 2 =>
        {
            let (id, name, mut path) = place_steps(&args[0])?;
            path.push(At::Index(&args[1]));
            Some((id, name, path))
        }
        _ => None,
    }
}

/// The place `a[k]` of `a[k] ?? d`, where a statement that reads the value and
/// writes another stores it: `(a[k] ?? d) += v` is `a[k] = (a[k] ?? d) + v`.
fn or_default(e: &Expr) -> Option<&Expr> {
    (e.as_or_default()).filter(|e| matches!(store_target(e), Some((.., Step::Index(_)))))
}

/// What an expression before a `=` is to a statement.
pub(crate) enum StoreShape {
    /// A place: the `=` stores into it.
    Place,
    /// `f()[0] = v`: an element of something with no address.
    OverIndex,
    /// `f()[0].x = v`: a field of such an element.
    OverField,
    /// Anything else: the statement ends before the `=`.
    Value,
}

/// Reads the expression at event `open` and returns its [`StoreShape`]. The shape
/// is read before the value parses, so an unreachable target gets its own refusal,
/// not an error from the right side.
///
/// `applies` says that the token is an operator's, `+=`, whose target may be
/// `a[k] ?? d` ([`or_default`]).
pub(crate) fn store_shape(
    view: View<'_>,
    open: usize,
    applies: bool,
    answers: &HashSet<String>,
) -> StoreShape {
    let e = Build::read(view, open, answers).expr();
    if applies && or_default(&e).is_some() {
        return StoreShape::Place;
    }
    let (mut under, mut fields) = (&e, 0);
    while let Expr::Field { expr, .. } = under {
        (under, fields) = (expr, fields + 1);
    }
    let over_index =
        matches!(under, Expr::Call { name, args, .. } if name == "@at" && args.len() == 2);
    match (store_target(&e).is_some(), over_index, fields) {
        (true, ..) => StoreShape::Place,
        (false, true, 0) => StoreShape::OverIndex,
        (false, true, _) => StoreShape::OverField,
        (false, false, _) => StoreShape::Value,
    }
}

/// Whether the call a statement names by `name` could write its array back. The
/// recognizer asks before it builds the statement's tree.
pub(crate) fn may_rebuild(name: &str, answers: &HashSet<String>) -> bool {
    crate::prelude::rebuilds(name)
        || (!answers.contains(name)
            && crate::prelude::method_builtin(name).is_some_and(crate::prelude::rebuilds))
}

/// Whether a statement's call `e` has a place to write its array back to, or
/// needs none ([`write_back`]). Any other receiver, a temporary, is a refusal,
/// not a silent write to a copy.
pub(crate) fn push_has_place(view: View<'_>, open: usize, answers: &HashSet<String>) -> bool {
    let mut e = Build::read(view, open, answers).expr();
    !matches!(&e, Expr::Call { name, .. } if crate::prelude::rebuilds(name))
        || write_back(&mut e).is_some()
}

/// The place a rebuild call such as `x.push(v)` writes back to when its value
/// is discarded, or the push lands on a copy. `sq.push(v)` is
/// `sq = @push(sq, v)`, `r.f.push(v)` is `r.f = @push(r.f, v)`,
/// `a[i].f.push(v)` is `a[i].f = @push(a[i].f, v)`; [`hoist_operands`] keeps an
/// index that calls to one evaluation. `(a[k] ?? d).push(v)` is
/// `a[k] = @push(a[k] ?? d, v)` ([`or_default`]). `pop`, `swapRemove` and `remove` return
/// a value and mutate, so they stay calls over their place. `None` where `e` is
/// no rebuild call over a variable, a field or an element of one.
fn write_back(e: &mut Expr) -> Option<&mut Expr> {
    fn has_root(e: &Expr) -> bool {
        match e {
            Expr::Var { .. } => true,
            Expr::Field { expr, .. } => has_root(expr),
            Expr::Call { name, args, .. } => {
                name == crate::project::AT && args.len() == 2 && has_root(&args[0])
            }
            _ => false,
        }
    }
    match e {
        Expr::Call { name, args, .. } if crate::prelude::rebuilds(name) => {
            let recv = args.first_mut()?;
            if or_default(recv).is_some() {
                return recv.as_or_default_mut();
            }
            Some(recv).filter(|place| has_root(place))
        }
        _ => None,
    }
}

/// The statement of `e` in statement position, whose value is discarded, after
/// the `let`s it pushes to `once`. A [`write_back`] call stores at the
/// receiver's root, as `r = ..` does. A `match` there may have block arms, and
/// the checker reads the mark. An arm that is a write-back call is the block
/// arm of its store, so `Some(x) => b.push(x)` and `Some(x) => { b.push(x) }`
/// are one statement.
fn discarded(mut e: Expr, line: usize, once: &mut Vec<Stmt>) -> Stmt {
    if let Some(s) = stored(&mut e, line, once) {
        return s;
    }
    if let Expr::Match { stmt_pos, arms, .. } = &mut e {
        *stmt_pos = true;
        for arm in arms {
            let ArmBody::Expr(x) = &mut arm.body else {
                continue;
            };
            let line = x.line();
            let mut stmts = Vec::new();
            let made = match x {
                Expr::Match { nest: Some(n), .. } if n.within.is_some() => {
                    let x = std::mem::replace(x, Expr::Bool(false, Id::NEW));
                    Some(discarded(x, line, &mut stmts))
                }
                _ => stored(x, line, &mut stmts),
            };
            if let Some(s) = made {
                stmts.push(s);
                arm.body = ArmBody::Block(Block { id: Id::NEW, stmts });
            }
        }
    }
    Stmt::expr(e)
}

/// `place op value`, what `place op= value` stores.
fn applied(op: BinOp, place: Expr, value: Expr, line: usize) -> Expr {
    let (start, end) = (place.start(), value.end());
    let mut e = Expr::Binary {
        id: Id::NEW,
        op,
        lhs: Box::new(place),
        rhs: Box::new(value),
        line,
    };
    e.starts(start);
    e.ends(end);
    e
}

/// Binds each operand of an index in the place `e` that a second reading would
/// evaluate again, root first, so `xs[next()] += 1` calls `next` once: `e`
/// reads the name, which `once` binds. A constant stays as written, and so do a
/// name and a field of one, unless an index after it is bound (`later`): in
/// `g[k][next()] += 1`, `next` may change `k`.
fn hoist_operands(e: &mut Expr, later: bool, line: usize, once: &mut Vec<Stmt>) {
    fn constant(e: &Expr) -> bool {
        matches!(e, Expr::Int(..) | Expr::Str(..) | Expr::Byte(..))
    }
    fn still(e: &Expr) -> bool {
        match e {
            Expr::Var { .. } => true,
            Expr::Field { expr, .. } => still(expr),
            _ => constant(e),
        }
    }
    match e {
        Expr::Field { expr, .. } => hoist_operands(expr, later, line, once),
        Expr::Call { args, .. } => {
            let [root, index] = &mut args[..] else { return };
            let later_or_here = later || !still(index);
            hoist_operands(root, later_or_here, line, once);
            if later_or_here && !constant(index) {
                // No name a source spells, and one per place, line and operand.
                let name = format!("{}at{line}_{}", crate::project::OPERAND, once.len());
                let read = Expr::var(&name, line);
                once.push(Stmt::let_(name, std::mem::replace(index, read), line));
            }
        }
        _ => {}
    }
}

/// The store of the [`write_back`] call `e`, which it moves out of `e`, after
/// the `let`s of [`hoist_operands`] it pushes to `once`; `None`, with `e`
/// untouched, where `e` is no such call.
fn stored(e: &mut Expr, line: usize, once: &mut Vec<Stmt>) -> Option<Stmt> {
    let place = write_back(e)?;
    hoist_operands(place, false, line, once);
    let step = store_target(place);
    let root = match place {
        Expr::Var { name, id, .. } => Some((name.clone(), Id::at(id.col()))),
        _ => None,
    };
    take_or_default(e);
    let value = std::mem::replace(e, Expr::Bool(false, Id::NEW));
    Some(match (step, root) {
        (Some((id, name, base, leaf)), _) => Stmt::Store {
            id,
            name,
            base,
            leaf,
            value,
            line,
        },
        (None, root) => {
            let (name, id) = root.expect("a place with no step is a name");
            Stmt::Assign {
                id,
                name,
                value,
                line,
            }
        }
    })
}

/// Makes the receiver `a[k] ?? d` of the [`write_back`] call `e` take the entry
/// out of its place, which the store of the call's result fills.
fn take_or_default(e: &mut Expr) {
    let Expr::Call { args, .. } = e else { return };
    let Some(place) = args.first_mut().and_then(Expr::as_or_default_mut) else {
        return;
    };
    let line = place.line();
    let entry = Box::new(std::mem::replace(place, Expr::Bool(false, Id::NEW)));
    let id = Id::NEW;
    *place = Expr::Consume {
        place: entry,
        line,
        id,
    };
}

/// Whether `await` and the postfix chain at event `open` mark a call, under any
/// `?` after it.
pub(crate) fn await_marks(view: View<'_>, open: usize, answers: &HashSet<String>) -> bool {
    let mut b = Build::read(view, open, answers);
    b.at += 1;
    let e = b.postfix();
    let mut at = &e;
    while let Expr::Try { expr, .. } = at {
        at = expr;
    }
    matches!(at, Expr::Call { .. })
}

/// Whether the `fork` at event `open` stands before a call.
pub(crate) fn fork_marks(view: View<'_>, open: usize, answers: &HashSet<String>) -> bool {
    let mut b = Build::read(view, open, answers);
    b.at += 1;
    matches!(b.postfix(), Expr::Call { .. })
}

/// The pattern and the scrutinee of the refutable `let` at event `open`, and
/// whether it has an `else`.
pub(crate) fn ref_let_parts(
    view: View<'_>,
    open: usize,
    answers: &HashSet<String>,
) -> (Written, Expr, bool) {
    Build::read(view, open, answers).ref_let_parts()
}

/// The type `tokens` spell, as a refusal prints it.
pub(crate) fn type_text(tokens: &[Token], answers: &HashSet<String>) -> String {
    let mut toks = tokens.to_vec();
    toks.push(Token {
        tok: Tok::Eof,
        line: 0,
        col: 0,
        end: (0, 0),
    });
    recognizer::read_type(&toks, answers, |view| {
        Build::read(view, 0, answers).type_().to_string()
    })
    .unwrap_or_default()
}

/// The name of the `type` declaration at event `open` when a refinement it
/// collected sits outside the one record of its base: a `&` wrapped the record in
/// [`Type::Merge`], or a union holds it, so there is no single record to
/// hang `Decl.field` on.
pub(crate) fn inline_where_outside_record(
    view: View<'_>,
    open: usize,
    answers: &HashSet<String>,
) -> Option<String> {
    let t = Build::read(view, open, answers).type_decl_parts();
    (!t.preds.is_empty() && !matches!(t.base, Type::Record(_))).then_some(t.name)
}

/// Reads a finished run into the declarations it closed. The tree takes each token's
/// payload it reads, so a name costs no second allocation; `tokens` holds no payload
/// of what the run read afterwards.
fn build(
    tokens: &mut [Token],
    run: &mut Run,
    answers: &HashSet<String>,
    imported: bool,
) -> (Program, Vec<SkimmedBody>) {
    let mut program = Program {
        imports: Vec::new(),
        type_decls: Vec::new(),
        intrinsic_types: Vec::new(),
        functions: Vec::new(),
        intrinsics: None,
        protocols: Vec::new(),
        contracts: Vec::new(),
        impls: Default::default(),
        globals: Vec::new(),
        tests: Vec::new(),
        benches: Vec::new(),
        theorems: Vec::new(),
        lemmas: Vec::new(),
        swaps: Vec::new(),
        theorem_imports: Default::default(),
        logic: None,
        module_to: Default::default(),
        module_to_line: 0,
        instance_state: std::sync::Arc::default(),
        // The loader fills this once every module is linked.
        keyed: false,
        anys: Default::default(),
        heads: Default::default(),
        words: Vec::new(),
        host: Host::default(),
        module_hashes: std::collections::BTreeMap::new(),
        units: 0,
        expansions: Default::default(),
        spellings: Default::default(),
        orders: Default::default(),
        param_orders: Default::default(),
        proved: Default::default(),
        proved_impls: Default::default(),
        reflectors: Default::default(),
        given: Default::default(),
        session: Default::default(),
        lazy: None,
        entered: Box::default(),
        seen: Default::default(),
        unclosed: Default::default(),
        islands: Default::default(),
        homes: Default::default(),
    };
    let mut bodies = Vec::new();
    let events = std::mem::take(&mut run.events);
    let mut b = Build::take(tokens, &mut run.holes, &events, answers);
    (program.module_to, program.module_to_line) = b.module_to();
    while b.at < events.len() {
        b.aliases.clear();
        b.item(&mut program, &mut bodies, imported, &run.skips);
        b.at += 1;
    }
    std::mem::take(&mut b.consts).release();
    if !program.module_to.is_empty() {
        program.narrow_exports();
    }
    program.keyed = b.keyed;
    program.anys = b.anys;
    program.heads = b.heads;
    program.words = b.words;
    (program, bodies)
}

/// A body a skim left unread: its function's line and column, the line and
/// column of its declaration's first token, its tokens, and the head of the
/// impl block that declares it ([`Skimmed::head`]).
type SkimmedBody = (
    (usize, usize),
    (usize, usize),
    std::ops::Range<usize>,
    Option<((usize, usize), (usize, usize))>,
);

/// Where a read gets its tokens. A check during the run reads them; the one read
/// after the run takes their payloads.
enum Src<'a> {
    Read(&'a [Token], &'a [HoleRun]),
    Take(&'a mut [Token], &'a mut [HoleRun]),
}

/// [`vector::call`] where the first argument, which goes, is the type `Simd`.
fn vector_fn(args: &mut Vec<Expr>, name: &str) -> Option<String> {
    if !matches!(args.first(), Some(Expr::Var { name, .. }) if name == "Simd") {
        return None;
    }
    args.remove(0);
    Some(vector::call(args, name))
}

/// Reads the type argument `a` as a constant if it is a name `count` holds for, which no
/// scope held as the argument was read.
fn name_const(a: &mut Arg, count: &dyn Fn(&str) -> bool) {
    if let Arg::Type(Type::Named(n) | Type::Param(n)) = a {
        if count(n) {
            *a = Arg::Const(Norm::param(n.to_string()));
        }
    }
}

/// [`name_const`] for each type argument in `t`.
fn name_consts(t: &mut Type, count: &dyn Fn(&str) -> bool) {
    crate::types::walk_type_mut(t, &mut |t| {
        if let Type::App(_, args) = t {
            if args
                .iter()
                .any(|a| matches!(a, Arg::Type(Type::Named(n) | Type::Param(n)) if count(n)))
            {
                args.iter_mut().for_each(|a| name_const(a, count));
            }
        }
    });
}

/// A read of [`Event`]s into the tree. The cursor is `at`.
struct Build<'a> {
    src: Src<'a>,
    events: &'a [Event],
    at: usize,
    answers: &'a HashSet<String>,
    /// What an `impl` body's `type Output = ..` bound. Resolving here means an impl
    /// method leaves the builder as an ordinary generic function. The cost: a `type`
    /// member must precede the methods that name it.
    aliases: std::collections::HashMap<String, Type>,
    /// Inline `field: T where pred` refinements collected in a `type` declaration's
    /// record, drained into synthetic validated types named `Decl.field`. `None`
    /// outside a type declaration.
    field_preds: Option<Vec<(String, Rules)>>,
    /// Whether the expression being read is a clause ([`Build::condition`]).
    in_clause: bool,
    /// Set within every `where`, whose expression runs as often as a check needs it.
    in_rule: bool,
    /// The annotations on a `type` declaration's fields and variants, in source
    /// order, drained into its [`TypeDecl::annotations`].
    member_anns: Vec<Annotation>,
    /// The defaults of the parameters just read, in order, which
    /// [`Build::shorter`] takes.
    defaults: Vec<Expr>,
    /// Their `///` docs, drained into its [`TypeDecl::member_docs`].
    member_docs: Vec<MemberDoc>,
    /// The fields of a `type` declaration's outermost record not marked
    /// `export`, drained into its [`TypeDecl::private_fields`].
    member_private: crate::ast::Private,
    /// Extra statements from a one-statement desugar. `stmt` returns the first and
    /// stashes the rest here; `block` drains them right after.
    extra_stmts: Vec<Stmt>,
    /// The cases of the patterns read so far ([`patterns::Arms::finish`]).
    cases: usize,
    /// The const, type and constructor parameters in scope, each with whether
    /// it names a type. A type argument reads a const one as a constant
    /// ([`Build::type_arg`]); `T.unit()` and `F.wrap(x)` call the static
    /// member of a type one's bound. A declaration pushes its binder's and
    /// truncates them as it closes.
    consts: Params,
    /// [`Program::keyed`].
    keyed: bool,
    /// The type arguments read so far of each type still open, the innermost last, so a
    /// type allocates no list to gather them.
    args: Vec<Arg>,
    /// [`Program::anys`].
    anys: std::collections::BTreeSet<String>,
    /// [`Program::heads`].
    heads: std::collections::BTreeSet<&'static str>,
    /// [`Program::words`].
    words: Vec<(usize, usize)>,
}

/// The parameters [`Build::consts`] holds: each name's span in one buffer, so
/// a declaration's binder copies no name into a string of its own, and
/// whether it names a type.
#[derive(Default)]
struct Params {
    names: String,
    spans: Vec<(std::ops::Range<usize>, bool)>,
}

thread_local! {
    /// The buffers of the last [`Params`] a parse handed back, so the next
    /// module's or body's parse reuses them.
    static SPARE: std::cell::Cell<Params> = std::cell::Cell::new(Params::default());
}

impl Params {
    /// Empty buffers, reused from the last parse on this thread.
    fn lease() -> Params {
        SPARE.with(|s| s.take())
    }

    /// Hands the buffers back for the next [`Params::lease`].
    fn release(mut self) {
        self.close((0, 0));
        SPARE.with(|s| s.set(self));
    }

    /// Whether `name` is in scope, naming a type where `typed`.
    fn has(&self, name: &str, typed: bool) -> bool {
        (self.spans.iter()).any(|(r, t)| *t == typed && &self.names[r.clone()] == name)
    }

    fn push(&mut self, name: &str, typed: bool) {
        let at = self.names.len();
        self.names.push_str(name);
        self.spans.push((at..self.names.len(), typed));
    }

    /// The mark [`Params::close`] truncates to.
    fn mark(&self) -> (usize, usize) {
        (self.names.len(), self.spans.len())
    }

    fn close(&mut self, (names, spans): (usize, usize)) {
        self.names.truncate(names);
        self.spans.truncate(spans);
    }
}

/// What [`Build::peek`] returns where the next event holds no token.
static NO_TOKEN: Tok = Tok::Eof;
/// What [`Build::peek`] returns for a reserved word that names a field.
static FIELD_NAME: Tok = Tok::Ident(Spelling::Static(""));
/// What a split leaves of a `>=`.
static REST_EQ: Tok = Tok::Eq;
static REST_GE: Tok = Tok::GtEq;
/// What a split leaves of a `>>`.
static REST_GT: Tok = Tok::Gt;

/// The parts of a `type` declaration, before its refinements become types.
struct TypeParts {
    line: usize,
    name: String,
    type_params: Vec<TypeParam>,
    type_bounds: crate::ast::Bounds,
    base: Type,
    predicate: Option<Rules>,
    limit: Option<Expr>,
    preds: Vec<(String, Rules)>,
}

/// The conjuncts of the result clause `rule` that hold of a call which passes
/// `value` for the parameter `name`, with `value` in its place. A conjunct over
/// a parameter whose default a clause cannot say, such as a call, is left out,
/// and so is an implication or a quantifier, which a function that only hands
/// on a call's result cannot prove of it.
fn put_in(rule: &Expr, name: &str, value: &Expr) -> Option<Expr> {
    fn sayable(e: &Expr) -> bool {
        match e {
            Expr::Int(..) | Expr::Bool(..) | Expr::Str(..) | Expr::Var { .. } => true,
            Expr::Field { expr, .. } | Expr::Unary { expr, .. } => sayable(expr),
            Expr::Binary { lhs, rhs, .. } => sayable(lhs) && sayable(rhs),
            _ => false,
        }
    }
    let mut parts = Vec::new();
    crate::core::check::split(rule, &mut parts);
    let sayable = sayable(value);
    let kept = parts.into_iter().filter_map(|p| {
        let mut p = p.clone();
        let (mut named, mut proved) = (false, false);
        crate::project::walk_bare(&mut p, &mut |e| {
            if matches!(e, Expr::Var { name: n, .. } if n == name) {
                named = true;
                *e = value.clone();
            }
            let implies = |op: &BinOp| *op == BinOp::Implies;
            proved |= matches!(e, Expr::Bounded { .. } | Expr::Forall { .. })
                || matches!(e, Expr::Binary { op, .. } if implies(op));
        });
        ((sayable || !named) && !proved).then_some(p)
    });
    kept.reduce(|lhs, rhs| Expr::Binary {
        op: BinOp::And,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        line: value.line(),
        id: Id::NEW,
    })
}

/// The name a chained comparison binds its operand `k` to.
fn link(k: usize) -> String {
    format!("@link{k}")
}

/// Whether a second read of `e` costs and changes nothing: a place or a constant. An
/// operator and an index may be a type's own member, which is a call.
fn rereads(e: &Expr) -> bool {
    match e {
        Expr::Var { .. } => true,
        Expr::Field { expr, .. } => rereads(expr),
        _ => constant(e),
    }
}

/// Whether `e` is built of literals alone, whose type is that of what it meets.
fn constant(e: &Expr) -> bool {
    match e {
        Expr::Int(..) | Expr::Float(..) | Expr::Bool(..) | Expr::Str(..) => true,
        Expr::Unary { expr, .. } => constant(expr),
        Expr::Binary { lhs, rhs, .. } => constant(lhs) && constant(rhs),
        _ => false,
    }
}

/// `e` as a value a name may hold: a copy of what it reads from a place.
fn owned(e: Expr) -> Expr {
    let place = match &e {
        Expr::Var { .. } | Expr::Field { .. } => true,
        Expr::Call { name, .. } => name == crate::project::AT,
        _ => false,
    };
    if !place {
        return e;
    }
    let line = e.line();
    let member = crate::prelude::Role::Copy.member(0);
    let name = crate::prelude::method_builtin(member).unwrap_or(member);
    let mut copy = Expr::call(name, vec![e], line);
    if let Expr::Call { form, .. } = &mut copy {
        *form = CallForm::Method;
    }
    copy
}

impl<'a> Build<'a> {
    /// The read after the run, which takes each token's payload.
    fn take(
        toks: &'a mut [Token],
        holes: &'a mut [HoleRun],
        events: &'a [Event],
        answers: &'a HashSet<String>,
    ) -> Build<'a> {
        Build {
            src: Src::Take(toks, holes),
            events,
            at: 0,
            answers,
            aliases: Default::default(),
            field_preds: None,
            in_clause: false,
            in_rule: false,
            member_anns: Vec::new(),
            defaults: Vec::new(),
            member_docs: Vec::new(),
            member_private: Default::default(),
            extra_stmts: Vec::new(),
            cases: 0,
            consts: Params::lease(),
            keyed: false,
            args: Vec::new(),
            anys: Default::default(),
            heads: Default::default(),
            words: Vec::new(),
        }
    }

    /// A read of `view` from event `at`, for a check during the run.
    fn read(view: View<'a>, at: usize, answers: &'a HashSet<String>) -> Build<'a> {
        Build {
            src: Src::Read(view.toks, view.holes),
            events: view.events,
            at,
            answers,
            aliases: Default::default(),
            field_preds: None,
            in_clause: false,
            in_rule: false,
            member_anns: Vec::new(),
            defaults: Vec::new(),
            member_docs: Vec::new(),
            member_private: Default::default(),
            extra_stmts: Vec::new(),
            cases: 0,
            consts: Params::default(),
            keyed: false,
            args: Vec::new(),
            anys: Default::default(),
            heads: Default::default(),
            words: Vec::new(),
        }
    }

    // The event cursor.

    /// The next event; a `Close` past the end, as a finished run has nothing after it.
    #[inline]
    fn event(&self) -> Event {
        self.events.get(self.at).copied().unwrap_or(Event::Close(0))
    }

    #[inline]
    fn toks(&self) -> &[Token] {
        match &self.src {
            Src::Read(toks, _) => toks,
            Src::Take(toks, _) => toks,
        }
    }

    /// The next event's first token.
    #[inline]
    fn token(&self) -> &Token {
        match self.event() {
            Event::Token(i)
            | Event::Rest(i)
            | Event::Tail(i)
            | Event::Word(i)
            | Event::Name(i)
            | Event::Bound(i)
            | Event::Open(_, i) => &self.toks()[i as usize],
            other => unreachable!("no token at {other:?}"),
        }
    }

    /// The token the next event consumed, or none where it opens a rule or closes.
    #[inline]
    fn peek(&self) -> &Tok {
        match self.event() {
            Event::Token(i) | Event::Word(i) | Event::Bound(i) => &self.toks()[i as usize].tok,
            Event::Name(_) => &FIELD_NAME,
            Event::Rest(i) => match self.toks()[i as usize].tok {
                Tok::GtEq => &REST_EQ,
                Tok::ShrEq => &REST_GE,
                _ => &REST_GT,
            },
            Event::Tail(_) => &REST_EQ,
            _ => &NO_TOKEN,
        }
    }

    /// A function's `where` clauses, with the bounds a guard puts on them:
    /// `where K: LawfulHash => self.has(k)`.
    fn where_clause(&mut self) -> (crate::ast::Bounds, Option<Rules>) {
        let mut bounds = crate::ast::Bounds::default();
        let mut rules: Option<Rules> = None;
        while self.eat(&Tok::Where) {
            let before = std::mem::take(&mut bounds);
            if self.guarded() {
                loop {
                    let tp = self.ident();
                    self.eat(&Tok::Colon);
                    let mut bs = vec![Bounded::plain(self.ident())];
                    while self.eat(&Tok::Plus) {
                        bs.push(Bounded::plain(self.ident()));
                    }
                    bounds.extend(&tp, bs);
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.eat(&Tok::FatArrow);
            }
            let differs = rules.is_some() && before != bounds;
            rules = Rules::join(rules, Some(self.rule(true)));
            if let (true, Some(rules)) = (differs, &mut rules) {
                rules.mixed = true;
            }
        }
        (bounds, rules)
    }

    /// Whether a guard stands here, `K: LawfulHash, V: Eq + Ord =>`. Its first tokens are
    /// those of a named rule, so the `=>` after the bounds is what tells.
    fn guarded(&self) -> bool {
        let mut n = 0;
        while matches!(self.peek_nth(n), Tok::Ident(_)) {
            n += 1;
            if !matches!(self.peek_nth(n), Tok::Colon | Tok::Plus | Tok::Comma) {
                return *self.peek_nth(n) == Tok::FatArrow;
            }
            n += 1;
        }
        false
    }

    /// The rules of every `where` that stands here: of a parameter, a result, a `let` or a
    /// loop if `words`, where `old` is a word, and of a type otherwise.
    fn rules(&mut self, words: bool) -> Option<Rules> {
        let mut rules = None;
        while self.eat(&Tok::Where) {
            rules = Rules::join(rules, Some(self.rule(words)));
        }
        rules
    }

    /// One rule after its `where`: `adult: value >= 18`, or the rule alone.
    fn rule(&mut self, words: bool) -> Rules {
        let named = matches!(self.peek(), Tok::Ident(_)) && *self.peek_next() == Tok::Colon;
        let name = named.then(|| {
            let name = self.ident();
            self.eat(&Tok::Colon);
            name
        });
        Rules::one(name, self.condition(words))
    }

    /// The expression of a rule. Its words are calls no program can spell
    /// ([`crate::core::check::word`]), so no pass takes one for a call of a declared
    /// function of that name.
    fn condition(&mut self, words: bool) -> Expr {
        (self.in_rule, self.in_clause) = (true, words);
        let e = self.expr();
        (self.in_rule, self.in_clause) = (false, false);
        e
    }

    /// The rules of a loop and what it counts down, which is their last conjunct.
    fn loop_rules(&mut self) -> Option<Rules> {
        let rules = self.rules(true);
        let at = self.binder_pos();
        let measure = self.eat_word("decreases").then(|| {
            self.words.push(at);
            let m = self.condition(true);
            Rules::from(Expr::call(crate::core::check::DECREASES, vec![m], at.0))
        });
        Rules::join(rules, measure)
    }

    /// The token the event after the next consumed, as [`Self::peek`].
    fn peek_next(&self) -> &Tok {
        self.peek_nth(1)
    }

    /// The token the `n`th event after the next consumed, as [`Self::peek`].
    fn peek_nth(&self, n: usize) -> &Tok {
        match self.events.get(self.at + n) {
            Some(Event::Token(i) | Event::Word(i) | Event::Bound(i)) => {
                &self.toks()[*i as usize].tok
            }
            Some(Event::Name(_)) => &FIELD_NAME,
            _ => &NO_TOKEN,
        }
    }

    /// Consumes the next event's token with its payload.
    #[inline]
    fn advance(&mut self) -> Tok {
        let event = self.event();
        let (Event::Token(i) | Event::Word(i) | Event::Name(i) | Event::Bound(i)) = event else {
            unreachable!("no token to take at {event:?}")
        };
        self.at += 1;
        if let Event::Name(_) = event {
            let word = self.toks()[i as usize].tok.keyword_text();
            return Tok::Ident(Spelling::Static(word.expect("a reserved word")));
        }
        match &mut self.src {
            Src::Read(toks, _) => toks[i as usize].tok.clone(),
            Src::Take(toks, _) => std::mem::replace(&mut toks[i as usize].tok, Tok::Eof),
        }
    }

    #[inline]
    fn eat(&mut self, want: &Tok) -> bool {
        let hit = std::mem::discriminant(self.peek()) == std::mem::discriminant(want);
        self.at += hit as usize;
        hit
    }

    fn eat_semi(&mut self) {
        self.eat(&Tok::Semi);
    }

    /// Takes the `>` that closes a generic list, which may be part of a `>>`, `>=` or `>>=`.
    fn eat_close(&mut self) -> bool {
        let hit = matches!(self.peek(), Tok::Gt | Tok::Shr | Tok::GtEq | Tok::ShrEq);
        self.at += hit as usize;
        hit
    }

    #[inline]
    fn at_rule(&self, kind: Kind) -> bool {
        matches!(self.event(), Event::Open(k, _) if k == kind)
    }

    /// Whether a rule consumed the next token as the word `word`.
    #[inline]
    fn at_word(&self, word: &str) -> bool {
        matches!(self.event(), Event::Word(_)) && matches!(self.peek(), Tok::Ident(w) if w == word)
    }

    /// Whether the next words are `await for`.
    fn at_await_for(&self) -> bool {
        self.at_word("await") && matches!(self.peek_next(), Tok::For)
    }

    /// Whether the next words are `await parallel`.
    fn at_await_parallel(&self) -> bool {
        self.at_word("await")
            && matches!(self.events.get(self.at + 1), Some(Event::Word(_)))
            && matches!(self.peek_next(), Tok::Ident(w) if w == "parallel")
    }

    /// Takes the word `word`, if a rule consumed it as one.
    fn eat_word(&mut self, word: &str) -> bool {
        let hit = self.at_word(word);
        self.at += hit as usize;
        hit
    }

    fn line(&self) -> usize {
        self.token().line
    }

    fn col(&self) -> usize {
        self.token().col
    }

    fn ident(&mut self) -> String {
        self.spelling().into()
    }

    /// The name here, for a [`Name`] of the tree.
    fn name(&mut self) -> Name {
        self.spelling().into()
    }

    /// The name here as the lexer spelled it, for a reader that may drop it.
    fn spelling(&mut self) -> Spelling {
        match self.advance() {
            Tok::Ident(name) => name,
            other => unreachable!("the grammar's name is {other:?}"),
        }
    }

    fn plain_str(&mut self) -> String {
        match self.advance() {
            Tok::Str(s) => s,
            other => unreachable!("the grammar's plain string is {other:?}"),
        }
    }

    /// Where the token here is spelled in the file; a hole's tokens stand where the
    /// hole does ([`crate::recognizer`]). Every binder's position comes from here.
    fn binder_pos(&self) -> (usize, usize) {
        (self.line(), self.col())
    }

    /// The last token the run consumed: the last of an expression the parser just built.
    fn last_token(&self) -> Option<&Token> {
        let events = &self.events[..self.at.min(self.events.len())];
        (events.iter().rev()).find_map(|e| match *e {
            Event::Token(i)
            | Event::Word(i)
            | Event::Name(i)
            | Event::Bound(i)
            | Event::Rest(i)
            | Event::Tail(i) => Some(&self.toks()[i as usize]),
            _ => None,
        })
    }

    /// Where the token here is spelled, as [`Build::binder_pos`] says.
    fn pos(&self) -> crate::gen::Pos {
        let (line, col) = self.binder_pos();
        crate::gen::Pos { line, col }
    }

    /// Where [`Build::last_token`] ends, as [`Build::last_end`] says.
    fn end_pos(&self) -> crate::gen::Pos {
        let (line, col) = self.last_end();
        crate::gen::Pos { line, col }
    }

    /// Where [`Build::last_token`] ends; `(0, 0)` before the first.
    fn last_end(&self) -> (usize, usize) {
        self.last_token().map_or((0, 0), |t| t.end)
    }

    /// Where [`Build::last_token`] starts; `(0, 0)` before the first.
    fn last_start(&self) -> (usize, usize) {
        self.last_token().map_or((0, 0), |t| (t.line, t.col))
    }

    /// The slot of a node that spells the name here: its column, as
    /// [`Build::binder_pos`] places a binder.
    fn spelled(&self) -> Id {
        Id::at(self.col())
    }

    fn binder(&mut self) -> Binder {
        let (line, col) = self.binder_pos();
        let name = self.ident();
        Binder {
            id: Id::started((line, col)),
            name,
            line,
            col,
        }
    }

    /// `( a, b, .. )`, the opening parenthesis consumed, each item read by `item`.
    fn list_to(&mut self, close: &Tok, mut item: impl FnMut(&mut Self)) {
        while !self.eat(close) {
            item(self);
            self.eat(&Tok::Comma);
        }
    }

    /// The arguments of a call up to its `)`, and the names the last ones have.
    fn args_to_paren(&mut self, out: &mut Vec<Expr>) -> Given {
        let mut names = Vec::new();
        self.list_to(&Tok::RParen, |b| {
            if matches!(b.peek(), Tok::Ident(_)) && b.peek_next() == &Tok::Colon {
                let (line, id) = (b.line(), b.spelled());
                let name = b.ident();
                b.at += 1;
                names.push(ArgName { name, line, id });
            }
            out.push(b.expr());
        });
        match names.is_empty() {
            true => Given::InOrder,
            false => Given::Named(names.into()),
        }
    }

    fn exprs_to_paren(&mut self, out: &mut Vec<Expr>) {
        self.list_to(&Tok::RParen, |b| out.push(b.expr()));
    }

    /// Consumes consecutive `///` tokens and returns them joined by newlines, or
    /// `None`. A blank line detaches an earlier block, and the block that survives
    /// sits directly above the declaration.
    fn take_docs(&mut self) -> Option<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut last_line = 0usize;
        while matches!(self.peek(), Tok::Doc(_)) {
            let line = self.line();
            if !lines.is_empty() && line > last_line + 1 {
                lines.clear();
            }
            if let Tok::Doc(t) = self.advance() {
                lines.push(t);
            }
            last_line = line;
        }
        if lines.is_empty() {
            return None;
        }
        // The token after the last doc, which no event may record: a refused
        // declaration's first token, or `Eof`.
        let next = self.toks()[self.doc_end()].line;
        if next > last_line + 1 {
            return None;
        }
        Some(lines.join("\n"))
    }

    /// The index of the token after the doc event just read.
    fn doc_end(&self) -> usize {
        match self.events[self.at - 1] {
            Event::Token(i) => i as usize + 1,
            other => unreachable!("a doc is a token, not {other:?}"),
        }
    }

    // Declarations.

    /// Reads one item of the file: its docs, `export`, and the declaration.
    fn item(
        &mut self,
        program: &mut Program,
        bodies: &mut Vec<SkimmedBody>,
        imported: bool,
        skips: &[std::ops::Range<usize>],
    ) {
        let start = match self.event() {
            Event::Token(_) | Event::Word(_) | Event::Name(_) | Event::Open(..) => {
                (self.line(), self.col())
            }
            _ => (0, 0),
        };
        let doc = self.take_docs();
        let mut annotations = self.annotations();
        let exported = self.eat(&Tok::Export);
        let export_to = self.export_to();
        let is_gen = self.eat_word("gen");
        let is_mut = self.eat(&Tok::Mut);
        match self.peek() {
            Tok::Fn => {
                let skimmed = bodies.len();
                let (mut f, _) = self.function(None, start, skips, bodies);
                f.is_gen = is_gen;
                f.doc = doc;
                f.exported = exported;
                f.export_to = export_to;
                f.is_mut = is_mut;
                annotations.append(&mut f.annotations);
                f.annotations = annotations;
                let claim = claim_of(&mut f);
                let shorter = self.shorter(&f, bodies.len() > skimmed);
                program.functions.push(f);
                program.functions.extend(shorter);
                program.functions.extend(claim);
            }
            Tok::Import => program.imports.push(self.import_decl()),
            Tok::Type if self.at_prop() => {
                let mut f = self.prop_decl();
                f.doc = doc;
                f.exported = exported;
                f.export_to = export_to;
                program.functions.push(f);
            }
            Tok::Type => {
                let mut ds = self.type_decl();
                annotations.append(&mut ds[0].annotations);
                ds[0].annotations = annotations;
                ds[0].doc = doc;
                ds[0].exported = exported;
                ds[0].export_to = export_to;
                program.type_decls.extend(ds);
            }
            Tok::Protocol => {
                let mut p = self.protocol_decl();
                p.doc = doc;
                p.exported = exported;
                p.export_to = export_to;
                program.protocols.push(p);
            }
            Tok::Impl => self.impl_block(program, skips, bodies),
            Tok::Let => {
                let mut g = self.global_decl();
                g.doc = doc;
                program.globals.push(g);
            }
            _ if self.at_word("setting") => {
                let mut g = self.global_decl();
                (g.doc, g.setting) = (doc, true);
                program.globals.push(g);
            }
            _ if self.at_word("contract") => {
                let mut c = self.contract_decl();
                c.doc = doc;
                c.exported = exported;
                c.export_to = export_to;
                program.contracts.push(c);
            }
            _ if self.at_word("extern") && matches!(self.peek_next(), Tok::Str(_)) => {
                self.at += 1;
                let library = self.plain_str();
                let record = matches!(self.peek_nth(2), Tok::Eq);
                if matches!(self.peek(), Tok::Type) && record {
                    let mut ds = self.type_decl();
                    crate::foreign::place(&mut ds[0], library);
                    annotations.append(&mut ds[0].annotations);
                    ds[0].annotations = annotations;
                    ds[0].doc = doc;
                    ds[0].exported = exported;
                    ds[0].export_to = export_to;
                    program.type_decls.extend(ds);
                    return;
                }
                if matches!(self.peek(), Tok::Type) {
                    let line = self.line();
                    self.at += 1;
                    let mut t = crate::foreign::type_decl(self.ident(), line);
                    (t.doc, t.exported, t.export_to) = (doc, exported, export_to);
                    self.eat_semi();
                    program.type_decls.push(t);
                    return;
                }
                if matches!(self.peek(), Tok::Impl) {
                    return self.foreign_impl(program, library);
                }
                // `extern_function` steps over two words, and one stands here.
                self.at -= 1;
                let mut f = self.extern_function(false);
                f.doc = doc;
                let callee = crate::foreign::Callee::Function(f.name.to_string());
                f.foreign = Some(Box::new(crate::foreign::Foreign::new(library, callee)));
                program.functions.push(f);
            }
            _ if self.at_word("extern") => {
                let mut f = self.extern_function(exported);
                f.doc = doc;
                program.functions.push(f);
            }
            _ if self.at_word("intrinsic") && matches!(self.peek_next(), Tok::Type) => {
                let line = self.line();
                self.at += 2;
                let name = self.ident();
                let type_params = self.type_param_binder(true).0;
                let mark = self.scope(&type_params);
                // The fields are read from source by `prelude::layouts`'s test, so
                // a load allocates nothing for them.
                if self.eat(&Tok::LBrace) {
                    while !matches!(self.peek(), Tok::RBrace | Tok::Eof) {
                        self.at += 1;
                    }
                    self.eat(&Tok::RBrace);
                }
                let limit = self.rules(false).map(Rules::whole);
                self.consts.close(mark);
                self.eat_semi();
                program.intrinsic_types.push(IntrinsicType {
                    name,
                    type_params,
                    limit,
                    exported,
                    doc,
                    line,
                });
            }
            _ if self.at_word("intrinsic") && !matches!(self.peek_next(), Tok::Fn) => {
                self.at += 1;
                let mut t = self.theorem(doc);
                t.is_intrinsic = true;
                t.exported = exported;
                t.export_to = export_to;
                self.eat_semi();
                match imported {
                    true => program.lemmas.push(t),
                    false => program.theorems.push(t),
                }
            }
            _ if self.at_word("intrinsic") => {
                let mut f = self.intrinsic_function(None);
                f.doc = doc;
                f.exported = exported;
                f.export_to = export_to;
                program.functions.push(f);
            }
            _ if self.at_word("theorem") => {
                let mut t = self.theorem(doc);
                t.exported = exported;
                t.export_to = export_to;
                match imported {
                    true => program.lemmas.push(t),
                    false => program.theorems.push(t),
                }
            }
            _ if self.at_word("test") || self.at_word("bench") => {
                let line = self.line();
                let test = self.at_word("test");
                self.at += 1;
                let name = self.plain_str();
                if !imported {
                    let mut body = self.block();
                    let marked = !annotations.is_empty();
                    if marked {
                        body.stmts.insert(0, plan_of(annotations, line));
                    }
                    let block = NamedBlock {
                        name,
                        body,
                        doc,
                        line,
                        marked,
                    };
                    match test {
                        true => program.tests.push(block),
                        false => program.benches.push(block),
                    }
                }
            }
            // `~^TopLevelExpected` consumed the stray token and recorded nothing.
            _ => {}
        }
    }

    /// The annotations here, on no member yet: `@name` or `@ns.name`, then
    /// `(args)` or `{ field: value }`.
    fn annotations(&mut self) -> Vec<Annotation> {
        let mut out = Vec::new();
        while matches!(self.peek(), Tok::At) {
            let (line, col) = (self.line(), self.col());
            self.at += 1;
            let first = self.ident();
            let (ns, name) = match self.eat(&Tok::Dot) {
                true => (Some(first), self.ident()),
                false => (None, first),
            };
            let expr = match (self.peek(), ns) {
                (Tok::LBrace, ns) => {
                    let name = ns.map_or(name.clone(), |ns| format!("{ns}.{name}"));
                    self.struct_lit(name, line)
                }
                (Tok::LParen, ns) => {
                    self.at += 1;
                    let mut args: Vec<Expr> = ns.iter().map(|ns| Expr::var(ns, line)).collect();
                    let form = match args.is_empty() {
                        true => CallForm::Plain,
                        false => CallForm::Method,
                    };
                    self.exprs_to_paren(&mut args);
                    Expr::Call {
                        id: Id::NEW,
                        name,
                        args,
                        form,
                        given: Given::InOrder,
                        mark: Mark::Plain,
                        type_args: Vec::new(),
                        line,
                    }
                }
                (_, Some(ns)) => Expr::field(Expr::var(ns, line), name, line),
                (_, None) => Expr::var(name, line),
            };
            out.push(Annotation {
                member: None,
                expr,
                line,
                col,
                generator: None,
            });
        }
        out
    }

    /// The paths of the file's `export module to "a", "b"`; empty without one, and the cursor
    /// stays at the first item then.
    fn module_to(&mut self) -> (std::sync::Arc<[String]>, usize) {
        let start = self.at;
        // A step over a doc leaves its text to the item that owns it.
        while matches!(self.peek(), Tok::Doc(_)) {
            self.at += 1;
        }
        if !self.eat(&Tok::Export) || !self.at_word("module") {
            self.at = start;
            return Default::default();
        }
        let line = self.line();
        self.at += 1;
        let to = self.export_to();
        self.eat_semi();
        (to, line)
    }

    /// The paths of an `export to "a", "b"` clause; empty without one.
    fn export_to(&mut self) -> std::sync::Arc<[String]> {
        if !self.eat_word("to") {
            return Default::default();
        }
        let mut out = vec![self.plain_str()];
        while self.eat(&Tok::Comma) {
            out.push(self.plain_str());
        }
        out.into()
    }

    /// `protocol Name { type A  fn m(self, p: T, ..) -> R; .. }`: method
    /// signatures and associated types. The `self` receiver is required
    /// and dropped from the stored parameters. An associated type parses as
    /// [`Type::Param`] and must precede the signatures that name it.
    fn protocol_decl(&mut self) -> ProtocolDecl {
        let line = self.line();
        self.at += 1;
        let name = self.ident();
        let mut requires = Vec::new();
        if self.eat(&Tok::Colon) {
            requires.push(self.ident());
            while self.eat(&Tok::Plus) {
                requires.push(self.ident());
            }
        }
        self.eat(&Tok::LBrace);
        let mut methods = Vec::new();
        let mut assoc = Vec::new();
        let mut sizes: Vec<(String, Type)> = Vec::new();
        let mut consts = Vec::new();
        let mut theorems = Vec::new();
        let mut derives = Vec::new();
        let mut operators = Vec::new();
        loop {
            let doc = self.take_docs();
            if self.eat(&Tok::RBrace) {
                break;
            }
            if self.at_word("theorem") {
                // `Self.unit()` in a claim is the implementing type's member.
                let mark = self.consts.mark();
                self.consts.push(crate::ast::SELF, true);
                theorems.push(self.theorem(doc));
                self.consts.close(mark);
                self.eat_semi();
                continue;
            }
            if self.at_word("derive") {
                derives.push(self.derive());
                self.eat_semi();
                continue;
            }
            if self.at_word("operator") {
                self.at += 1;
                let written = self.expr();
                self.eat(&Tok::FatArrow);
                operators.push((written, self.expr()));
                self.eat_semi();
                continue;
            }
            if self.eat(&Tok::Type) {
                let name = self.ident();
                if self.eat(&Tok::Colon) {
                    sizes.push((name.clone(), self.type_()));
                }
                let default = self.eat(&Tok::Eq).then(|| self.type_());
                assoc.push((name, default));
                self.eat_semi();
                continue;
            }
            if self.eat(&Tok::Let) {
                let n = self.ident();
                self.eat(&Tok::Colon);
                consts.push((n, self.type_()));
                self.eat_semi();
                continue;
            }
            let mline = self.line();
            self.at += 1;
            let mname = self.ident();
            let (type_params, type_bounds) = self.type_param_binder(false);
            let mark = self.scope(&type_params);
            self.eat(&Tok::LParen);
            let recv = self.at_self().then(|| {
                let cap = self.capability();
                self.eat(&Tok::Vself);
                let ty = self.eat(&Tok::Colon).then(|| self.type_());
                crate::ast::Receiver { cap, ty }
            });
            let mut params = Vec::new();
            let mut names = Vec::new();
            let mut param_caps = Vec::new();
            let mut param_effects = Vec::new();
            let mut more = match recv {
                Some(_) => self.eat(&Tok::Comma),
                None => !matches!(self.peek(), Tok::RParen),
            };
            while more {
                names.push(self.ident());
                self.eat(&Tok::Colon);
                param_caps.push(self.capability());
                params.push(self.type_());
                param_effects.push(self.effects());
                more = self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::RParen);
            }
            self.eat(&Tok::RParen);
            let mut result_cap = None;
            let ret = if self.eat(&Tok::Arrow) {
                result_cap = self.result_capability();
                self.type_()
            } else {
                Type::Unit
            };
            let clause = self.rules(true);
            let effects = self.effects().unwrap_or_default();
            self.eat_semi();
            self.consts.close(mark);
            let mut sig = MethodSig {
                name: mname,
                doc,
                recv,
                type_params,
                type_bounds,
                params,
                names,
                param_caps,
                param_effects,
                ret,
                result_cap,
                clause,
                effects,
                line: mline,
            };
            // `Self<A>` applies the constructor an impl names.
            for t in sig.types_mut() {
                crate::types::walk_type_mut(t, &mut |t| {
                    if let Type::App(h @ Head::Decl(_), _) = t {
                        if *h == Head::Decl(crate::ast::SELF.into()) {
                            *h = Head::Param(crate::ast::SELF.into());
                        }
                    }
                });
            }
            methods.push(sig);
        }
        for t in methods.iter_mut().flat_map(MethodSig::types_mut) {
            name_consts(t, &|n| sizes.iter().any(|(s, _)| s == n));
        }
        ProtocolDecl {
            exported: false,
            export_to: Default::default(),
            module: None,
            name,
            doc: None,
            requires,
            assoc,
            sizes,
            consts,
            methods,
            theorems,
            derives,
            operators,
            line,
        }
    }

    /// `derive m { start s  field(acc, a, b) => step  apart d }` in a
    /// protocol body ([`crate::ast::Derive`]).
    fn derive(&mut self) -> crate::ast::Derive {
        let line = self.line();
        self.at += 1;
        let member = self.ident();
        self.eat(&Tok::LBrace);
        self.at += 1; // `start`
        let start = self.clause();
        self.at += 1; // `field`
        let field = self.clause();
        let stop = self.at_word("stop").then(|| {
            self.at += 2; // `stop if`
            self.expr()
        });
        let word = |p: &mut Self, w: &str| {
            p.at_word(w).then(|| {
                p.at += 1;
                p.clause()
            })
        };
        let finish = word(self, "finish");
        let apart = word(self, "apart");
        self.eat(&Tok::RBrace);
        crate::ast::Derive {
            member,
            start,
            field,
            stop,
            finish,
            apart,
            line,
        }
    }

    /// `(a, b) => body`, the binders optional: one clause of a derivation.
    fn clause(&mut self) -> crate::ast::Clause {
        let mut binders = Vec::new();
        if self.eat(&Tok::LParen) {
            binders.push(self.ident());
            while self.eat(&Tok::Comma) {
                binders.push(self.ident());
            }
            self.eat(&Tok::RParen);
        }
        self.eat(&Tok::FatArrow);
        crate::ast::Clause {
            binders,
            body: self.expr(),
        }
    }

    /// `contract Name { let m: T = d  fn m(a: T) -> R  fn *(a: T) -> R }`: a module
    /// contract, the exports a module may have.
    ///
    /// It differs from [`Self::protocol_decl`] in two ways: member `///` docs are
    /// kept for the LSP, and member type parameters are implicit, recognized by
    /// spelling ([`is_member_type_param`]).
    fn contract_decl(&mut self) -> ContractDecl {
        let line = self.line();
        self.at += 1;
        let name = self.ident();
        self.eat(&Tok::LBrace);
        let mut members: Vec<ContractMember> = Vec::new();
        loop {
            let doc = self.take_docs();
            if self.eat(&Tok::RBrace) {
                break;
            }
            let mline = self.line();
            members.push(match self.eat(&Tok::Let) {
                true => self.contract_value_member(doc, mline),
                false => self.contract_fn_member(doc, mline),
            });
        }
        ContractDecl {
            name,
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            members,
            line,
        }
    }

    /// `let name: Type [= default]` in a contract. A default makes the member
    /// optional.
    fn contract_value_member(&mut self, doc: Option<String>, line: usize) -> ContractMember {
        let name = self.ident();
        self.eat(&Tok::Colon);
        let ty = self.contract_member_type();
        let default = self.eat(&Tok::Eq).then(|| Box::new(self.expr()));
        self.eat_semi();
        ContractMember {
            name,
            doc,
            kind: ContractMemberKind::Value { ty, default },
            line,
        }
    }

    /// `fn name(a: T, ..) -> R [= default]`, or the open rule `fn *(a: T, ..) -> R`,
    /// in a contract. Parameter names are not kept: a contract constrains arity and
    /// types. The default is an expression of the return type and makes the member
    /// optional.
    fn contract_fn_member(&mut self, doc: Option<String>, line: usize) -> ContractMember {
        self.at += 1;
        let name = match self.eat(&Tok::Star) {
            true => OPEN_RULE_NAME.to_string(),
            false => self.ident(),
        };
        self.eat(&Tok::LParen);
        // `fn *(..) -> R` constrains the return type only.
        let variadic = self.eat(&Tok::DotDot);
        let mut params = Vec::new();
        self.list_to(&Tok::RParen, |b| {
            b.at += 1;
            b.eat(&Tok::Colon);
            params.push(b.contract_member_type());
        });
        let ret = match self.eat(&Tok::Arrow) {
            true => self.contract_member_type(),
            false => Type::Unit,
        };
        let default = self.eat(&Tok::Eq).then(|| Box::new(self.expr()));
        self.eat_semi();
        ContractMember {
            name,
            doc,
            kind: ContractMemberKind::Fn {
                params,
                ret,
                default,
                variadic,
            },
            line,
        }
    }

    /// A type in a contract member, with its implicit type parameters rewritten to
    /// [`Type::Param`] by spelling ([`is_member_type_param`]).
    fn contract_member_type(&mut self) -> Type {
        let mut ty = self.type_();
        mark_member_type_params(&mut ty);
        ty
    }

    /// `impl P for T { fn m(self, ..) -> R { .. } .. }`: a type's methods for a
    /// protocol, each `self` typed to `T`.
    ///
    /// `impl<T> P for C<T>` binds type variables for the target and every method.
    /// `type Output = T` binds an associated type, substituted as the methods
    /// read, so a method returning `Output` leaves here returning `T`.
    ///
    /// A `type` member must come before the methods that name it. Deferring would
    /// need a substitution pass over every body, where a missed `Type::Param`
    /// lowers to `void` silently; one ordering rule with a diagnostic is cheaper.
    /// `impl P for T { .. }`, or `impl T { .. }`, whose functions join
    /// `program.functions` as `T.f` ([`owned_name`]).
    fn impl_block(
        &mut self,
        program: &mut Program,
        skips: &[std::ops::Range<usize>],
        bodies: &mut Vec<SkimmedBody>,
    ) {
        let (line, col) = (self.line(), self.col());
        self.at += 1;
        // An imported module's block of intrinsic members is skipped, its head too.
        let head = self.events[self.at..].iter().position(|e| match *e {
            Event::Token(t) => matches!(self.toks()[t as usize].tok, Tok::LBrace | Tok::For),
            Event::Skipped(_) => true,
            _ => false,
        });
        if let Some(n) = head.filter(|n| matches!(self.events[self.at + n], Event::Skipped(_))) {
            self.at += n + 1;
            return;
        }
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        self.impl_members(
            program,
            skips,
            bodies,
            (line, col),
            type_params,
            type_bounds,
        );
        self.consts.close(mark);
    }

    /// `impl T { .. }` after `extern "library"`: the functions of a type of `library`.
    fn foreign_impl(&mut self, program: &mut Program, library: String) {
        let (line, col) = (self.line(), self.col());
        self.at += 1;
        let of = self.ident();
        let ty = Type::Named(of.as_str().into());
        self.eat(&Tok::LBrace);
        loop {
            let doc = self.take_docs();
            if self.eat(&Tok::RBrace) {
                break;
            }
            // `intrinsic_function` steps over two words, and one stands here.
            let line = self.line();
            self.at -= 1;
            let mut f = self.intrinsic_function(Some((&ty, &of)));
            f.line = line;
            let name = f.name.rsplit('.').next().unwrap_or_default().to_string();
            let callee = crate::foreign::Callee::Member {
                of: of.clone(),
                name,
            };
            (f.doc, f.is_intrinsic, f.is_extern) = (doc, false, true);
            f.foreign = Some(Box::new(crate::foreign::Foreign::new(
                library.clone(),
                callee,
            )));
            program.functions.push(f);
        }
        (program.impls).push(crate::foreign::release(library, of, (line, col)));
    }

    /// The rest of [`Build::impl_block`], after its binder.
    fn impl_members(
        &mut self,
        program: &mut Program,
        skips: &[std::ops::Range<usize>],
        bodies: &mut Vec<SkimmedBody>,
        (line, col): (usize, usize),
        mut type_params: Vec<TypeParam>,
        type_bounds: crate::ast::Bounds,
    ) {
        if !matches!(self.peek_next(), Tok::For) {
            let ty = self.type_();
            stand_for(&mut type_params, &ty);
            let key = crate::types::owner_key(&ty)
                .map_or_else(|| ty.to_string(), std::borrow::Cow::into_owned);
            let head = Some(((line, col), (self.line(), self.col())));
            self.eat(&Tok::LBrace);
            let (mut places, mut parts) = (Vec::new(), Vec::new());
            loop {
                let start = (self.line(), self.col());
                let doc = self.take_docs();
                if self.eat(&Tok::RBrace) {
                    break;
                }
                let skimmed = bodies.len();
                let owner = Some((&ty, key.as_str()));
                let (mut f, place) = match self.at_word("intrinsic") {
                    true => (self.intrinsic_function(owner), None),
                    false => self.function(owner, start, skips, bodies),
                };
                if let Some(b) = bodies.get_mut(skimmed) {
                    b.3 = head;
                }
                f.doc = doc;
                let own = std::mem::replace(&mut f.type_params, type_params.clone());
                f.type_params.extend(own);
                for (p, bs) in &type_bounds {
                    f.type_bounds.extend(p, bs.iter().cloned());
                }
                if let Some(gives) = place {
                    self.defaults.clear();
                    match gives {
                        Capability::Modify => parts.push(f),
                        _ => places.push(f),
                    }
                    continue;
                }
                let claim = claim_of(&mut f);
                let shorter = self.shorter(&f, bodies.len() > skimmed);
                program.functions.push(f);
                program.functions.extend(shorter);
                program.functions.extend(claim);
            }
            for (protocol, places) in [(crate::ast::OWN, places), (crate::ast::PARTS, parts)] {
                if places.is_empty() {
                    continue;
                }
                program.impls.push(ImplBlock {
                    protocol: protocol.to_string(),
                    type_params: type_params.clone(),
                    type_bounds: type_bounds.clone(),
                    ty: ty.clone(),
                    assoc: Vec::new(),
                    consts: Vec::new(),
                    methods: Vec::new(),
                    flattened: Vec::new(),
                    places,
                    proofs: Vec::new(),
                    derived: false,
                    implied: false,
                    module: None,
                    line,
                    col,
                });
            }
            return;
        }
        let protocol = self.ident();
        self.eat(&Tok::For);
        let ty = self.type_();
        stand_for(&mut type_params, &ty);
        let head = Some(((line, col), (self.line(), self.col())));
        self.eat(&Tok::LBrace);
        let mut methods = Vec::new();
        let mut places = Vec::new();
        let mut assoc = Vec::new();
        let mut consts = Vec::new();
        let mut proofs = Vec::new();
        loop {
            let start = (self.line(), self.col());
            let doc = self.take_docs();
            if self.eat(&Tok::RBrace) {
                break;
            }
            if self.at_word("theorem") {
                let line = self.line();
                self.at += 1;
                let col = self.col();
                let name = self.ident();
                self.eat(&Tok::LBrace);
                let tactics = self.proof();
                proofs.push(crate::ast::ImplProof {
                    name,
                    given: false,
                    tactics,
                    line,
                    col,
                });
                continue;
            }
            if self.eat(&Tok::Let) {
                let n = self.ident();
                self.eat(&Tok::Colon);
                let ty = self.type_();
                self.eat(&Tok::Eq);
                consts.push((n, ty, self.expr()));
                self.eat_semi();
                continue;
            }
            if self.eat(&Tok::Type) {
                let aname = self.ident();
                self.eat(&Tok::Eq);
                let bound = self.fixed();
                if let Arg::Type(t) = &bound {
                    self.aliases.insert(aname.clone(), t.clone());
                }
                assoc.push((aname, bound));
                self.eat_semi();
                continue;
            }
            let intrinsic = self.at_word("intrinsic");
            self.at += intrinsic as usize;
            let skimmed = bodies.len();
            let (mut m, place_cap) = self.impl_method(&ty, intrinsic, start, skips, bodies);
            m.doc = doc;
            if let Some(b) = bodies.get_mut(skimmed) {
                b.3 = head;
            }
            let own = std::mem::replace(&mut m.type_params, type_params.clone());
            m.type_params.extend(own);
            for (p, bs) in &type_bounds {
                m.type_bounds.insert(p.clone(), bs.clone());
            }
            // A capability result makes a member a projection: it goes in
            // [`ImplBlock::places`], never into the flattened methods.
            if place_cap.is_some() {
                places.push(m);
            } else {
                methods.push(m);
            }
        }
        program.impls.push(ImplBlock {
            protocol,
            type_params,
            type_bounds,
            ty,
            assoc,
            consts,
            methods,
            flattened: Vec::new(),
            places,
            proofs,
            derived: false,
            implied: false,
            module: None,
            line,
            col,
        });
    }

    /// Whether a member's parameters start with `self`, after a capability
    /// or none.
    fn at_self(&self) -> bool {
        let cap = |t: &Tok| matches!(t, Tok::Ident(w) if Capability::from_word(w).is_some());
        matches!(self.peek(), Tok::Vself) || (cap(self.peek()) && *self.peek_next() == Tok::Vself)
    }

    /// The word a rule consumed before a type or `self`: `read self`, `consume T`;
    /// [`Capability::Read`] without one. `Array` and the other constructors are words
    /// too, and name no capability.
    fn capability(&mut self) -> Capability {
        if let (Event::Word(_), Tok::Ident(id)) = (self.event(), self.peek()) {
            if let Some(c) = Capability::from_word(id) {
                self.at += 1;
                return c;
            }
        }
        Capability::Read
    }

    /// The `read` / `modify` a result may carry: access to a place the receiver
    /// keeps.
    fn result_capability(&mut self) -> Option<Capability> {
        if let (Event::Word(_), Tok::Ident(id)) = (self.event(), self.peek()) {
            let c = Capability::from_word(id);
            self.at += c.is_some() as usize;
            return c;
        }
        None
    }

    /// One `fn m(read|modify|consume self, ..) -> R { .. }` in an `impl`: a
    /// [`Function`] whose first parameter is `self`, typed to the implementing type
    /// and carrying the receiver's capability. A bare `self` is `read`. An
    /// `intrinsic` member has no body.
    fn impl_method(
        &mut self,
        self_ty: &Type,
        intrinsic: bool,
        start: (usize, usize),
        skips: &[std::ops::Range<usize>],
        bodies: &mut Vec<SkimmedBody>,
    ) -> (Function, Option<Capability>) {
        let line = self.line();
        self.at += 1;
        let col = self.col();
        let name = self.name();
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        self.eat(&Tok::LParen);
        let mut params = Vec::new();
        let mut more = !matches!(self.peek(), Tok::RParen);
        if self.at_self() {
            let capability = self.capability();
            let (self_line, self_col) = self.binder_pos();
            self.eat(&Tok::Vself);
            let ty = match self.eat(&Tok::Colon) {
                true => self.type_(),
                false => self_ty.clone(),
            };
            params.push(Param {
                id: Id::started((self_line, self_col)),
                name: crate::lexer::shared("self"),
                capability,
                ty,
                line: self_line,
                col: self_col,
                clause: None,
                effects: None,
                default: None,
            });
            more = self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::RParen);
        }
        while more {
            let (line, col) = self.binder_pos();
            let pname = self.name();
            self.eat(&Tok::Colon);
            let capability = self.capability();
            let ty = self.type_();
            let effects = self.effects();
            params.push(Param {
                id: Id::started((line, col)),
                name: pname,
                capability,
                ty,
                line,
                col,
                clause: None,
                effects,
                default: None,
            });
            more = self.eat(&Tok::Comma) && !matches!(self.peek(), Tok::RParen);
        }
        self.eat(&Tok::RParen);
        let (ret, result_cap, (clause_bounds, ret_clause)) = if self.eat(&Tok::Arrow) {
            let rc = self.result_capability();
            let ty = self.type_();
            (ty, rc, self.where_clause())
        } else {
            (Type::Unit, None, Default::default())
        };
        let effects = self.effects().unwrap_or_default();
        let body = match intrinsic {
            true => {
                self.eat_semi();
                Block {
                    id: Id::NEW,
                    stmts: Vec::new(),
                }
            }
            false => self.skimmable_block((line, col), start, skips, bodies),
        };
        self.consts.close(mark);
        (
            Function {
                exported: false,
                export_to: Default::default(),
                module: None,
                name,
                doc: None,
                type_params,
                type_bounds,
                params,
                ret,
                ret_clause,
                clause_bounds,
                body: Body::Written(body),
                line,
                col,
                is_extern: false,
                foreign: None,
                is_export_extern: false,
                is_gen: false,
                is_mut: false,
                caller_line: false,
                is_intrinsic: intrinsic,
                claim: None,
                effects,
                proof: Vec::new(),
                annotations: Vec::new(),
                rules: None,
            },
            result_cap,
        )
    }

    /// `theorem name<T>(params) where claim { tactics }`.
    fn theorem(&mut self, doc: Option<String>) -> Theorem {
        let line = self.line();
        self.at += 1;
        let col = self.col();
        let name = self.name();
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        let params = self.params(None);
        self.eat(&Tok::Where);
        let claim = self.condition(false);
        let stated = self.last_end();
        // A protocol's theorem may state the proof of an impl that writes
        // none.
        let tactics = match self.eat(&Tok::LBrace) {
            true => self.proof(),
            false => Vec::new(),
        };
        self.consts.close(mark);
        Theorem {
            name,
            type_params,
            type_bounds,
            params,
            claim,
            tactics,
            is_intrinsic: false,
            exported: false,
            export_to: Default::default(),
            of: None,
            given_by: None,
            module: None,
            doc,
            line,
            col,
            stated,
            end: self.last_end(),
        }
    }

    /// The tactics after a `{`, through its `}`.
    fn proof(&mut self) -> Vec<TacticAt> {
        let tactics = self.tactics(&Tok::RBrace);
        self.eat(&Tok::RBrace);
        tactics
    }

    /// The tactics before `end` or a `,`, with the `;` between them dropped.
    fn tactics(&mut self, end: &Tok) -> Vec<TacticAt> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                Tok::Semi => self.at += 1,
                t if t == end || *t == Tok::Comma || *t == Tok::Eof => return out,
                _ => {
                    let from = self.pos();
                    let tactic = self.tactic();
                    let to = self.end_pos();
                    out.push(TacticAt { tactic, from, to });
                }
            }
        }
    }

    fn tactic(&mut self) -> Tactic {
        let word = self.ident();
        match &*word {
            "intro" => {
                self.eat(&Tok::LParen);
                let mut names = Vec::new();
                while !self.eat(&Tok::RParen) {
                    names.push(self.ident());
                    self.eat(&Tok::Comma);
                }
                Tactic::Intro(names)
            }
            "exact" => Tactic::Exact(self.expr()),
            "apply" => Tactic::Apply(self.expr()),
            "rw" => Tactic::Rw(self.lemmas()),
            "simp" => Tactic::Simp(self.lemmas()),
            "ring" => Tactic::Ring,
            "rfl" => Tactic::Rfl,
            "omega" => Tactic::Omega,
            "bounds" => Tactic::Bounds,
            "decide" => Tactic::Decide,
            "turns" => Tactic::Turns,
            "induction" => {
                let on = self.ident();
                Tactic::Induction(on, self.tactic_arms())
            }
            "cases" => {
                let on = self.expr();
                Tactic::Cases(on, self.tactic_arms())
            }
            other => unreachable!("the grammar's tactic is {other}"),
        }
    }

    /// The arms of `induction` or `cases`, in braces.
    fn tactic_arms(&mut self) -> Vec<TacticArm> {
        self.eat(&Tok::LBrace);
        let mut arms = Vec::new();
        while !self.eat(&Tok::RBrace) {
            let from = self.pos();
            let ctor = match self.peek() {
                Tok::True | Tok::False => {
                    let b = matches!(self.peek(), Tok::True);
                    self.advance();
                    b.to_string()
                }
                _ => self.ident(),
            };
            let mut names = Vec::new();
            if self.eat(&Tok::LParen) {
                while !self.eat(&Tok::RParen) {
                    names.push(self.ident());
                    self.eat(&Tok::Comma);
                }
            }
            while self.eat(&Tok::Comma) {
                names.push(self.ident());
            }
            self.eat(&Tok::FatArrow);
            let tactics = self.tactics(&Tok::RBrace);
            let to = self.end_pos();
            self.eat(&Tok::Comma);
            arms.push(TacticArm {
                ctor,
                names,
                tactics,
                from,
                to,
            });
        }
        arms
    }

    /// `(e, ..)`, or nothing.
    fn lemmas(&mut self) -> Vec<Expr> {
        let mut out = Vec::new();
        if self.eat(&Tok::LParen) {
            while !self.eat(&Tok::RParen) {
                out.push(self.expr());
                self.eat(&Tok::Comma);
            }
        }
        out
    }

    /// `import { a, b } from "path"`; `from` is contextual. `import type { .. }`
    /// marks a JSON Schema import; the loader dispatches on the path's extension.
    /// `import * as ns from <source>` binds one name and adds none of the target's
    /// exports to the flat namespace.
    fn import_decl(&mut self) -> ImportDecl {
        let (line, col) = (self.line(), self.col());
        self.at += 1;
        let mut names = Vec::new();
        let mut namespace = None;
        let mut types = false;
        if self.eat(&Tok::Star) {
            self.at += 1;
            namespace = Some(self.ident());
        } else {
            types = self.eat(&Tok::Type);
            self.eat(&Tok::LBrace);
            self.list_to(&Tok::RBrace, |b| {
                let col = b.col();
                let original = b.ident();
                // `as` is contextual: only between an import name and its `,` or `}`.
                let alias = b.eat_word("as").then(|| b.ident());
                names.push(ImportName {
                    original,
                    alias,
                    col,
                });
            });
        }
        self.at += 1;
        let source_at = (self.line(), self.col());
        let source = self.import_source();
        self.eat_semi();
        ImportDecl {
            names,
            namespace,
            types,
            source,
            line,
            col,
            source_at,
        }
    }

    /// The source after `from`: a module path string, or a generator call
    /// `gen(args...)` run at compile time.
    fn import_source(&mut self) -> ImportSource {
        if matches!(self.peek(), Tok::Str(_)) {
            return ImportSource::Path(self.plain_str());
        }
        let line = self.line();
        let name = self.ident();
        self.eat(&Tok::LParen);
        let mut args = Vec::new();
        self.exprs_to_paren(&mut args);
        ImportSource::Generator { name, args, line }
    }

    fn type_decl(&mut self) -> Vec<TypeDecl> {
        let t = self.type_decl_parts();
        let (name, line) = (t.name, t.line);
        // Each inline refinement becomes a synthetic validated type named
        // `Decl.field`; the `.` keeps it out of the user namespace. The field's type is
        // rewritten to it, so validation applies unchanged.
        let mut base = t.base;
        let mut decls = Vec::with_capacity(1 + t.preds.len());
        if !t.preds.is_empty() {
            let Type::Record(fields) = &mut base else {
                unreachable!("InlineWhereBase refused this declaration")
            };
            for (fname, pred) in t.preds {
                let synthetic = format!("{name}.{fname}");
                let field = fields
                    .iter_mut()
                    .find(|f| f.name == fname)
                    .expect("collected predicate names an existing field");
                decls.push(TypeDecl {
                    proved: false,
                    written: None,
                    sum: None,
                    limit: None,
                    released: false,
                    library: None,
                    exported: false,
                    export_to: Default::default(),
                    module: None,
                    name: synthetic.clone(),
                    doc: None,
                    type_params: Vec::new(),
                    type_bounds: Default::default(),
                    base: std::mem::replace(&mut field.ty, Type::Named(synthetic.into())),
                    predicate: Some(pred),
                    members: Vec::new(),
                    annotations: Vec::new(),
                    member_docs: Vec::new(),
                    private_fields: Default::default(),
                    measure: None,
                    line,
                });
            }
        }
        decls.insert(
            0,
            TypeDecl {
                proved: false,
                written: None,
                sum: None,
                limit: t.limit,
                released: false,
                library: None,
                name,
                exported: false,
                export_to: Default::default(),
                module: None,
                doc: None,
                type_params: t.type_params,
                type_bounds: t.type_bounds,
                base,
                predicate: t.predicate,
                members: Vec::new(),
                annotations: std::mem::take(&mut self.member_anns),
                member_docs: std::mem::take(&mut self.member_docs),
                private_fields: std::mem::take(&mut self.member_private),
                measure: None,
                line,
            },
        );
        decls
    }

    fn type_decl_parts(&mut self) -> TypeParts {
        let line = self.line();
        self.at += 1;
        let name = self.ident();
        let (type_params, type_bounds) = self.type_param_binder(true);
        let mark = self.scope(&type_params);
        self.eat(&Tok::Eq);
        // The collector is what makes `where` legal in field position.
        self.field_preds = Some(Vec::new());
        let base = self.type_();
        let preds = self.field_preds.take().unwrap_or_default();
        let predicate = self.rules(false);
        let (limit, predicate) = crate::limits::split(predicate, &type_params);
        self.eat_semi();
        self.consts.close(mark);
        TypeParts {
            line,
            name,
            type_params,
            type_bounds,
            base,
            predicate,
            limit,
            preds,
        }
    }

    /// Keeps the doc of the field or variant `name` for its declaration.
    fn member_doc(&mut self, doc: Option<String>, name: &str) {
        self.member_docs.extend(doc.map(|doc| MemberDoc {
            member: name.to_string(),
            doc,
        }));
    }

    /// `{ field: Type, ... }`, the brace consumed: a record type. In a `type`
    /// declaration a field may carry an inline refinement
    /// (`age: Int64 where value >= 18`); the trailing `where` after `}` states the
    /// cross-field invariant.
    fn record_type(&mut self) -> Type {
        // Only the outermost record of a `type` declaration collects refinements:
        // `take()` hides the collector from nested, anonymous records.
        let outer = self.field_preds.take();
        let mut local: Vec<(String, Rules)> = Vec::new();
        let mut fields = Vec::new();
        let mut at = 0;
        self.list_to(&Tok::RBrace, |b| {
            let doc = b.take_docs();
            let anns = b.annotations();
            let exported = b.eat(&Tok::Export);
            let name = b.ident();
            b.member_doc(doc, &name);
            if outer.is_some() && !exported {
                b.member_private.mark(at, &name);
            }
            at += 1;
            b.member_anns.extend(anns.into_iter().map(|a| Annotation {
                member: Some(name.clone()),
                ..a
            }));
            b.eat(&Tok::Colon);
            // `field: lazy T`. `lazy` is contextual: read only where a field's
            // type begins, a position no call occupies, so `std/web/pages`'s `lazy(..)` keeps its
            // name.
            let lazy = b.eat_word("lazy");
            let ty = b.type_();
            let ty = if lazy { Type::Lazy(Box::new(ty)) } else { ty };
            local.extend(b.rules(false).map(|r| (name.clone(), r)));
            fields.push(Field {
                name,
                ty,
                placed: false,
            });
        });
        if let Some(mut prev) = outer {
            prev.extend(local);
            self.field_preds = Some(prev);
        }
        Type::Record(fields)
    }

    /// An optional `<T: Bound + Other, N: UInt32>` binder, empty when no `<`
    /// follows. Shared by `fn`, `impl<..>` and `type`, so an impl keeps its
    /// bounds. A parameter the grammar bounds by an integer type alone is a
    /// const parameter, with no bound. A `decl` binder, a type declaration's,
    /// bounds a parameter by one type: a lowerCamelCase one is a value of it.
    fn type_param_binder(&mut self, decl: bool) -> (Vec<TypeParam>, crate::ast::Bounds) {
        let mut type_params = Vec::new();
        let mut type_bounds: crate::ast::Bounds = Default::default();
        if self.eat(&Tok::Lt) {
            while !self.eat_close() {
                let name = self.ident();
                let (mut kind, mut default) = (crate::ast::Kind::Type, None);
                // `F<_>`: a constructor, its one hole written.
                if self.eat(&Tok::Lt) {
                    self.at += 1;
                    self.eat_close();
                    kind = crate::ast::Kind::Ctor;
                }
                if self.eat(&Tok::Colon) {
                    let mut bounds = Vec::new();
                    match decl {
                        true if name.starts_with(|c: char| c.is_ascii_lowercase()) => {
                            kind = crate::ast::Kind::Value(self.type_());
                        }
                        true => bounds.push(Bounded::plain(self.type_().to_string())),
                        false => bounds.push(self.type_bound()),
                    }
                    while self.eat(&Tok::Plus) {
                        bounds.push(self.type_bound());
                    }
                    if let Some(b) = bounds.first() {
                        if kind == crate::ast::Kind::Type && bounds.len() == 1 {
                            kind = crate::ast::Kind::of_bound(&b.protocol);
                        }
                        if matches!(kind, crate::ast::Kind::Type | crate::ast::Kind::Ctor) {
                            type_bounds.insert(name.clone(), bounds);
                        }
                    }
                }
                if self.eat(&Tok::Eq) {
                    let mark = self.scope(&type_params);
                    default = Some(match (self.type_arg(), kind.int_type()) {
                        // An integer parameter's name is a constant's.
                        (Arg::Type(Type::Named(n)), Some(_)) => {
                            Arg::Const(Norm::param(n.to_string()))
                        }
                        (a, _) => a,
                    });
                    self.consts.close(mark);
                }
                type_params.push(TypeParam {
                    name,
                    kind,
                    default,
                    of: None,
                    refined: None,
                });
                self.eat(&Tok::Comma);
            }
        }
        // A bound may name a parameter the binder declares after it.
        let count = |n: &str| {
            let named = type_params.iter().find(|tp| tp.name == *n);
            named.is_some_and(|tp| tp.kind.int_type().is_some())
        };
        for (_, a) in (type_bounds.values_mut().flatten()).flat_map(|b| &mut b.fixes) {
            name_const(a, &count);
            let Arg::Type(t) = a else { continue };
            name_consts(t, &count);
            crate::types::walk_type_mut(t, &mut |t| {
                if let Type::Named(n) = t {
                    if type_params.iter().any(|tp| tp.name == *n) {
                        *t = Type::Param(std::mem::take(n));
                    }
                }
            });
        }
        (type_params, type_bounds)
    }

    /// What an associated type is fixed to: a type, or the integer of one that is a constant.
    fn fixed(&mut self) -> Arg {
        match self.type_() {
            Type::Param(n) if self.consts.has(&n, false) => Arg::Const(Norm::param(n.to_string())),
            Type::Literal(l) => match *l {
                Literal::Int(v) => Arg::Const(Norm::lit(i128::from(v))),
                l => Arg::Type(Type::Literal(Box::new(l))),
            },
            t => Arg::Type(t),
        }
    }

    /// A bound of a type parameter: `Mul`, or `Mul<Other = K, Output = V>`.
    fn type_bound(&mut self) -> Bounded {
        let mut b = Bounded::plain(self.ident());
        if self.eat(&Tok::Lt) {
            while !self.eat_close() {
                let assoc = self.ident();
                self.eat(&Tok::Eq);
                b.fixes.push((assoc, self.fixed()));
                self.eat(&Tok::Comma);
            }
        }
        b
    }

    /// Puts the const, type and constructor parameters of `type_params` in scope, and returns
    /// the mark a declaration truncates [`Build::consts`] to as it closes.
    fn scope(&mut self, type_params: &[TypeParam]) -> (usize, usize) {
        use crate::ast::Kind;
        let mark = self.consts.mark();
        let typed = |tp: &TypeParam| matches!(tp.kind, Kind::Ctor | Kind::Type);
        let consts = (type_params.iter()).filter(|tp| tp.kind.int_type().is_some() || typed(tp));
        for tp in consts {
            self.consts.push(&tp.name, typed(tp));
        }
        mark
    }

    /// A type argument: a literal, arithmetic, or a const parameter in scope
    /// is a constant, and anything else a type.
    fn type_arg(&mut self) -> Arg {
        let op = |t: &Tok| {
            matches!(
                t,
                Tok::Plus | Tok::Minus | Tok::Star | Tok::Slash | Tok::Percent
            )
        };
        match self.peek() {
            // `404 | 500` is a union of literal types; one literal alone is a
            // constant.
            Tok::Int(_) | Tok::True | Tok::False if *self.peek_next() == Tok::Pipe => {
                Arg::Type(self.type_())
            }
            Tok::Int(_) | Tok::LParen => Arg::Const(self.const_sum()),
            // `(N)` and `(8)` are the constants they group.
            _ if self.at_rule(Kind::TupleType) => match self.type_() {
                Type::Param(n) if self.consts.has(&n, false) => {
                    Arg::Const(Norm::param(n.to_string()))
                }
                Type::Literal(l) => match *l {
                    Literal::Int(v) => Arg::Const(Norm::lit(i128::from(v))),
                    l => Arg::Type(Type::Literal(Box::new(l))),
                },
                t => Arg::Type(t),
            },
            Tok::True | Tok::False => {
                let b = matches!(self.peek(), Tok::True);
                self.at += 1;
                Arg::Bool(b)
            }
            // A member's receiver as a value type's argument: `Key<self>`.
            Tok::Vself => {
                self.at += 1;
                Arg::Type(Type::Named("self".into()))
            }
            Tok::Ident(_) if self.at_word(Norm::MIN) || self.at_word(Norm::MAX) => {
                Arg::Const(self.const_sum())
            }
            Tok::Ident(_) if op(self.peek_next()) => Arg::Const(self.const_sum()),
            Tok::Ident(_) if *self.peek_next() == Tok::Dot && op(self.peek_nth(3)) => {
                Arg::Const(self.const_sum())
            }
            Tok::Ident(n)
                if self.consts.has(n, false) && matches!(self.event(), Event::Bound(_)) =>
            {
                Arg::Const(Norm::param(self.ident()))
            }
            _ => Arg::Type(self.type_()),
        }
    }

    /// `a + b - c`: the grammar's `Const`.
    fn const_sum(&mut self) -> Norm {
        let mut n = self.const_term();
        loop {
            if self.eat(&Tok::Plus) {
                n = n.add(&self.const_term());
            } else if self.eat(&Tok::Minus) {
                n = n.sub(&self.const_term());
            } else {
                return n;
            }
        }
    }

    /// `a * b / c % d`: the grammar's `CTerm`.
    fn const_term(&mut self) -> Norm {
        let mut n = self.const_atom();
        loop {
            if self.eat(&Tok::Star) {
                n = n.mul(&self.const_atom());
            } else if self.eat(&Tok::Slash) {
                n = n.div(&self.const_atom());
            } else if self.eat(&Tok::Percent) {
                n = n.rem(&self.const_atom());
            } else {
                return n;
            }
        }
    }

    /// A literal, `( .. )`, `min( .. )`, `max( .. )`, a name or `B.SIZE`: the
    /// grammar's `CAtom`. The checker refuses a name that is no const
    /// parameter in scope.
    fn const_atom(&mut self) -> Norm {
        if self.eat(&Tok::LParen) {
            let n = self.const_sum();
            self.eat(&Tok::RParen);
            return n;
        }
        if let Tok::Int(_) = self.peek() {
            let Tok::Int(v) = self.advance() else {
                unreachable!("peeked an integer")
            };
            // The token holds the 64 bits, and a sign is no part of it.
            return Norm::lit(i128::from(v as u64));
        }
        let word = self.at_word(Norm::MIN) || self.at_word(Norm::MAX);
        let name = self.ident();
        if !word && self.eat(&Tok::Dot) {
            return Norm::param(format!("{name}.{}", self.ident()));
        }
        if !word {
            return Norm::param(name);
        }
        self.eat(&Tok::LParen);
        let first = self.const_sum();
        let mut rest = Vec::new();
        while self.eat(&Tok::Comma) {
            rest.push(self.const_sum());
        }
        self.eat(&Tok::RParen);
        match name == Norm::MIN {
            true => Norm::min(first, rest),
            false => Norm::max(first, rest),
        }
    }

    /// `(name: [capability] Type [where clause] [= default], ..)`: a function's
    /// parameter list, parentheses included. In `impl T { .. }`, `owner` is
    /// `T`, and a first `[capability] self` is a parameter of type `T`.
    fn params(&mut self, owner: Option<&Type>) -> Vec<Param> {
        self.eat(&Tok::LParen);
        let mut params = Vec::new();
        if let Some(ty) = owner {
            let capability = self.capability();
            let (line, col) = self.binder_pos();
            if self.eat(&Tok::Vself) {
                params.push(Param {
                    id: Id::started((line, col)),
                    name: crate::lexer::shared("self"),
                    capability,
                    ty: ty.clone(),
                    line,
                    col,
                    clause: None,
                    effects: None,
                    default: None,
                });
                self.eat(&Tok::Comma);
            }
        }
        self.list_to(&Tok::RParen, |b| {
            let anns = b.annotations();
            let (line, col) = b.binder_pos();
            let name = b.name();
            b.member_anns.extend(anns.into_iter().map(|a| Annotation {
                member: Some(name.to_string()),
                ..a
            }));
            b.eat(&Tok::Colon);
            let capability = b.capability();
            let ty = b.type_();
            let effects = b.effects();
            let clause = b.rules(true);
            let value = b.eat(&Tok::Eq).then(|| b.expr());
            let default = value.as_ref().map(crate::checker::pred_summary);
            b.defaults.extend(value);
            params.push(Param {
                id: Id::started((line, col)),
                name,
                capability,
                ty,
                line,
                col,
                clause,
                effects,
                default,
            });
        });
        params
    }

    /// `effects a + b`: the words, or `None` where no clause stands.
    fn effects(&mut self) -> Option<Vec<String>> {
        if !self.eat_word("effects") {
            return None;
        }
        let mut words = vec![self.ident()];
        while self.eat(&Tok::Plus) {
            words.push(self.ident());
        }
        Some(words)
    }

    /// The body of the function named at `at`, whose declaration starts at
    /// `start`: the empty block where the run skimmed it, its range of `skips`
    /// recorded in `bodies`.
    fn skimmable_block(
        &mut self,
        at: (usize, usize),
        start: (usize, usize),
        skips: &[std::ops::Range<usize>],
        bodies: &mut Vec<SkimmedBody>,
    ) -> Block {
        let Event::Skipped(k) = self.event() else {
            return self.block();
        };
        self.at += 1;
        bodies.push((at, start, skips[k as usize].clone(), None));
        Block {
            id: Id::NEW,
            stmts: Vec::new(),
        }
    }

    /// `fn name<...>(params) -> Ret effects a + b { body }`, of `impl owner { .. }` where
    /// `owner` is given with its home key, which names the function
    /// ([`owned_name`]). With `skipped`, the recognizer skimmed the body.
    fn function(
        &mut self,
        owner: Option<(&Type, &str)>,
        start: (usize, usize),
        skips: &[std::ops::Range<usize>],
        bodies: &mut Vec<SkimmedBody>,
    ) -> (Function, Option<Capability>) {
        let line = self.line();
        self.at += 1;
        let col = self.col();
        let Tok::Ident(written) = self.advance() else {
            unreachable!("the grammar has a name here")
        };
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        let params = self.params(owner.map(|(ty, _)| ty));
        let annotations = std::mem::take(&mut self.member_anns);
        // No `-> Type` means Unit.
        let (place, ret) = match self.eat(&Tok::Arrow) {
            true => (self.result_capability(), self.type_()),
            false => (None, Type::Unit),
        };
        // A projection is found by its receiver's impls, as one of a protocol is.
        let name: Name = match owner {
            Some((_, key)) if place.is_none() => owned_name(key, &written).into(),
            _ => written.into(),
        };
        let (clause_bounds, ret_clause) = self.where_clause();
        let effects = self.effects().unwrap_or_default();
        let body = self.skimmable_block((line, col), start, skips, bodies);
        let proof = self.proof_block();
        self.consts.close(mark);
        let f = Function {
            name,
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            type_params,
            type_bounds,
            params,
            ret,
            ret_clause,
            clause_bounds,
            body: Body::Written(body),
            line,
            col,
            is_extern: false,
            foreign: None,
            is_export_extern: false,
            // The caller sets these when `gen` or `mut` preceded `fn`.
            is_gen: false,
            is_mut: false,
            caller_line: false,
            is_intrinsic: false,
            claim: None,
            effects,
            proof,
            annotations,
            rules: None,
        };
        (f, place)
    }

    /// The function each call of `f` that leaves arguments out calls
    /// ([`crate::ast::short_name`]), in the order of the parameters whose
    /// default it passes: `f@1(a) { return f@2(a, X) }`. A default is thus
    /// written once, reads the parameters before its own, and runs at the call.
    /// Its result holds what `f`'s does, with the default in the place of the
    /// parameter ([`put_in`]). None where the parse `skimmed` `f`'s body: the
    /// parse that reads `f`'s declaration again declares them.
    fn shorter(&mut self, f: &Function, skimmed: bool) -> Vec<Function> {
        let defaults = std::mem::take(&mut self.defaults);
        if defaults.is_empty() || skimmed {
            return Vec::new();
        }
        let first = f.params.len() - defaults.len();
        // The checker refuses any other list.
        let taken = |p: &Param| p.default.is_some() && p.capability != Capability::Modify;
        if !f.params[first..].iter().all(taken) {
            return Vec::new();
        }
        let mut rule = f.ret_clause.clone();
        let mut shorter: Vec<Function> = Vec::with_capacity(defaults.len());
        for (k, value) in defaults.into_iter().enumerate().rev() {
            let n = first + k;
            rule = (rule.into_iter())
                .flat_map(Rules::into_rules)
                .filter_map(|(of, r)| {
                    let put = put_in(&r, &f.params[n].name, &value)?;
                    Some(Rules::one(of, put))
                })
                .reduce(Rules::and);
            let params: Vec<Param> = (f.params[..n].iter())
                .map(|p| Param {
                    id: Id::NEW,
                    ..p.clone()
                })
                .collect();
            let line = f.params[n].line;
            let read = params.iter().map(|p| Expr::Var {
                name: p.name.to_string(),
                line,
                id: Id::NEW,
            });
            let call = Expr::Call {
                id: Id::NEW,
                name: crate::ast::short_name(&f.name, n + 1),
                args: read.chain([value]).collect(),
                given: Given::InOrder,
                mark: Mark::Plain,
                type_args: Vec::new(),
                form: CallForm::Plain,
                line,
            };
            let ret = Stmt::Return {
                value: Some(call),
                line,
                id: Id::NEW,
            };
            shorter.push(Function {
                type_params: f.type_params.clone(),
                type_bounds: f.type_bounds.clone(),
                clause_bounds: match rule {
                    Some(_) => f.clause_bounds.clone(),
                    None => Default::default(),
                },
                ret_clause: rule.clone(),
                line: f.line,
                is_gen: f.is_gen,
                is_mut: f.is_mut,
                ..Function::synth(
                    crate::ast::short_name(&f.name, n),
                    params,
                    f.ret.clone(),
                    vec![ret],
                )
            });
        }
        shorter.reverse();
        if f.writes_await() {
            shorter.iter_mut().for_each(Function::mark_short);
        }
        shorter
    }

    /// Whether the `type` here declares a proposition by its rules, whose
    /// parameters come before any `=`.
    fn at_prop(&self) -> bool {
        (2..)
            .map(|n| self.peek_nth(n))
            .find(|t| matches!(t, Tok::LParen | Tok::Eq | Tok::Eof))
            .is_some_and(|t| *t == Tok::LParen)
    }

    /// `type P<T>(params) -> Prop = { Rule(params) where claim, .. }`: a
    /// proposition by its rules, as the function that answers it.
    fn prop_decl(&mut self) -> Function {
        let line = self.line();
        self.at += 1;
        let col = self.col();
        let name = self.name();
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        let params = self.params(None);
        self.eat(&Tok::Arrow);
        let ret = self.type_();
        self.eat(&Tok::Eq);
        self.eat(&Tok::LBrace);
        let (mut rules, mut stmts) = (Vec::new(), Vec::new());
        self.list_to(&Tok::RBrace, |b| {
            let doc = b.take_docs();
            let (line, col) = (b.line(), b.col());
            let name = b.ident();
            let over = match b.peek() {
                Tok::LParen => b.params(None),
                _ => Vec::new(),
            };
            b.eat(&Tok::Where);
            let claim = (over.into_iter().rev()).fold(b.condition(false), |body, p| Expr::Forall {
                id: Id::NEW,
                var: p.name.as_str().to_string(),
                ty: p.ty,
                body: Box::new(body),
                line: p.line,
            });
            rules.push(PropRule {
                name,
                doc,
                line,
                col,
            });
            stmts.push(Stmt::Return {
                value: Some(claim),
                line,
                id: Id::NEW,
            });
        });
        self.eat_semi();
        self.consts.close(mark);
        Function {
            name,
            exported: false,
            export_to: Default::default(),
            module: None,
            doc: None,
            type_params,
            type_bounds,
            params,
            ret,
            ret_clause: None,
            clause_bounds: Bounds::default(),
            body: Body::Written(Block { id: Id::NEW, stmts }),
            annotations: Vec::new(),
            line,
            col,
            is_extern: false,
            foreign: None,
            is_export_extern: false,
            is_gen: false,
            is_mut: false,
            caller_line: false,
            is_intrinsic: false,
            claim: None,
            effects: Vec::new(),
            proof: Vec::new(),
            rules: Some(rules),
        }
    }

    /// `proof { case name => tactics .. }` after a function's body, or nothing.
    fn proof_block(&mut self) -> Vec<ProofCase> {
        let mut out = Vec::new();
        if !self.eat_word("proof") {
            return out;
        }
        self.eat(&Tok::LBrace);
        while self.eat_word("case") {
            let line = self.line();
            let mut name = self.ident();
            if self.eat(&Tok::Dot) {
                name = format!("{name}.{}", self.ident());
            } else if self.eat(&Tok::LParen) {
                name = format!("{name}({})", self.ident());
                self.eat(&Tok::RParen);
            }
            self.eat(&Tok::FatArrow);
            let mut tactics = Vec::new();
            while !self.at_word("case") && !matches!(self.peek(), Tok::RBrace | Tok::Eof) {
                match self.peek() {
                    Tok::Semi => self.at += 1,
                    _ => tactics.push(self.tactic()),
                }
            }
            out.push(ProofCase {
                name,
                tactics,
                line,
            });
        }
        self.eat(&Tok::RBrace);
        out
    }

    /// `intrinsic fn name<T>(params) -> Ret effects a + b`: a signature with no
    /// body, of `impl owner { .. }` where `owner` is given as for [`function`].
    /// A result spelled `Never` is the call that does not return.
    fn intrinsic_function(&mut self, owner: Option<(&Type, &str)>) -> Function {
        let line = self.line();
        self.at += 2;
        let col = self.col();
        let name: Name = match (owner, self.advance()) {
            (Some((_, key)), Tok::Ident(f)) => owned_name(key, &f).into(),
            (None, Tok::Ident(f)) => f.into(),
            (_, other) => unreachable!("the grammar's name is {other:?}"),
        };
        let (type_params, type_bounds) = self.type_param_binder(false);
        let mark = self.scope(&type_params);
        let params = self.params(owner.map(|(ty, _)| ty));
        let ret = match self.eat(&Tok::Arrow) {
            true => match self.type_() {
                Type::Named(n) if n == "Never" => Type::Never,
                t => t,
            },
            false => Type::Unit,
        };
        let (clause_bounds, ret_clause) = self.where_clause();
        let effects = self.effects().unwrap_or_default();
        self.eat_semi();
        self.consts.close(mark);
        Function {
            type_params,
            type_bounds,
            line,
            col,
            is_intrinsic: true,
            claim: None,
            effects,
            ret_clause,
            clause_bounds,
            ..Function::synth(name, params, ret, Vec::new())
        }
    }

    /// `extern fn name(params) -> Ret`; `exported` says `export` preceded it.
    ///
    /// - `extern fn f(..)` is a JS import: the host supplies the body.
    /// - `export extern fn f(..) { .. }` is a Vyrn function exported to JS. The checker
    ///   enforces the ABI type domain.
    fn extern_function(&mut self, exported: bool) -> Function {
        let line = self.line();
        self.at += 2;
        let col = self.col();
        let name = self.name();
        // An extern has no generic parameters: the ABI is monomorphic.
        let params = self.params(None);
        let ret = match self.eat(&Tok::Arrow) {
            true => self.type_(),
            false => Type::Unit,
        };
        let effects = self.effects().unwrap_or_default();
        let body = match exported {
            true => self.block(),
            false => {
                self.eat_semi();
                Block {
                    id: Id::NEW,
                    stmts: Vec::new(),
                }
            }
        };
        Function {
            name,
            exported,
            export_to: Default::default(),
            module: None,
            doc: None,
            type_params: Vec::new(),
            type_bounds: Default::default(),
            params,
            ret,
            ret_clause: None,
            clause_bounds: Default::default(),
            body: Body::Written(body),
            line,
            col,
            is_extern: !exported,
            foreign: None,
            is_export_extern: exported,
            is_gen: false,
            is_mut: false,
            caller_line: false,
            is_intrinsic: false,
            claim: None,
            effects,
            proof: Vec::new(),
            annotations: Vec::new(),
            rules: None,
        }
    }

    // Types.

    /// A type, possibly a union `A | B | ...` of intersections. `|` binds
    /// loosest, so `fn() -> A | B` returns the union.
    fn type_(&mut self) -> Type {
        let first = self.intersection();
        if !matches!(self.peek(), Tok::Pipe) {
            return first;
        }
        let mut members = vec![first];
        while self.eat(&Tok::Pipe) {
            members.push(self.intersection());
        }
        Type::Union(members)
    }

    /// A type, possibly an intersection `A & B & ...` (left-associative
    /// `Merge<A, B>`).
    fn intersection(&mut self) -> Type {
        let mut t = self.type_atom();
        while self.eat(&Tok::Amp) {
            let rhs = self.type_atom();
            t = Type::Merge(Box::new(t), Box::new(rhs));
        }
        t
    }

    fn type_atom(&mut self) -> Type {
        // A name the recognizer found bound: an associated type, or a parameter.
        if let Event::Bound(_) = self.event() {
            let name = self.ident();
            // `F<A>` applies the constructor parameter `F`; the checker holds
            // a parameter of another kind to no arguments.
            if self.eat(&Tok::Lt) {
                let mut args = Vec::new();
                while !self.eat_close() {
                    args.push(self.type_arg());
                    self.eat(&Tok::Comma);
                }
                return Type::App(Head::Param(name.into()), args.into());
            }
            return match self.aliases.get(&name) {
                Some(bound) => bound.clone(),
                None => Type::Param(name.into()),
            };
        }
        if self.eat(&Tok::LBrace) {
            return self.record_type();
        }
        if self.at_rule(Kind::TupleType) {
            self.at += 2;
            let mut parts = Vec::new();
            self.list_to(&Tok::RParen, |b| parts.push(b.type_()));
            self.at += 1;
            return match parts.len() {
                1 => parts.remove(0),
                _ => Type::tuple(parts),
            };
        }
        if let Some(l) = self.literal() {
            return Type::Literal(Box::new(l));
        }
        // `fn(T, U) -> R`, or `fn(T)` for a Unit return. The checker
        // restricts it to a parameter position.
        if self.eat(&Tok::Fn) {
            self.eat(&Tok::LParen);
            let mut params = Vec::new();
            self.list_to(&Tok::RParen, |b| params.push(b.type_()));
            let ret = match self.eat(&Tok::Arrow) {
                true => self.type_(),
                false => Type::Unit,
            };
            return Type::Fn(params, Box::new(ret));
        }
        if self.at_word("any") {
            self.at += 1;
            let mut of = self.ident();
            while self.eat(&Tok::Dot) {
                of = format!("{of}.{}", self.ident());
            }
            let mut fixes = Vec::new();
            if self.eat(&Tok::Lt) {
                while !self.eat_close() {
                    let a = self.ident();
                    self.eat(&Tok::Eq);
                    fixes.push((a, self.type_arg()));
                    self.eat(&Tok::Comma);
                }
            }
            let any = crate::any::fixed(&of, fixes);
            self.anys.insert(of);
            return any;
        }
        // `ns.User` / `ns.Box<T>`: the loader checks `ns` and rewrites the
        // dotted name to the resolved declaration, so no later pass sees a dot.
        // A module names few types often, so each name is allocated once.
        let mut full = crate::lexer::shared(self.spelling().as_str());
        while self.eat(&Tok::Dot) {
            full = format!("{full}.{}", self.spelling().as_str()).into();
        }
        let from = self.args.len();
        let applied = self.eat(&Tok::Lt);
        while applied && !self.eat_close() {
            let a = self.type_arg();
            self.args.push(a);
            self.eat(&Tok::Comma);
        }
        let t = crate::spelled::written(&full, &mut self.args[from..]);
        let args = self.args.drain(from..);
        if let Some(t) = t {
            drop(args);
            self.heads.extend(t.called_head());
            if let Some((key, _)) = t.map_of() {
                self.keyed |= !crate::prelude::built_in(crate::prelude::Role::Hashable.name(), key);
            }
            return t;
        }
        if applied {
            // A module's own `Int` wins, as std/logic/arithmetic's does.
            let args: Args = args.collect();
            if let ([Arg::Const(n)], true) = (args.as_slice(), self.sizes(&full)) {
                return Type::sized(&*full == "Int", n.clone());
            }
            return Type::App(Head::Decl(full), args);
        }
        Type::Named(full)
    }

    /// Whether `name` is `Int` or `UInt` with no declaration or import of the module
    /// under that name.
    fn sizes(&self, name: &str) -> bool {
        crate::types::is_sized(name) && !self.answers.contains(name)
    }

    /// The grammar's `Literal`, or a pattern's byte, where one is next.
    fn literal(&mut self) -> Option<Literal> {
        let negative = self.eat(&Tok::Minus);
        let l = match self.peek() {
            Tok::Int(n) if negative => Literal::Int(-i128::from(*n as u64)),
            Tok::Int(n) => Literal::Int(i128::from(*n as u64)),
            Tok::Byte(b) => Literal::Int(i128::from(*b)),
            Tok::True => Literal::Bool(true),
            Tok::False => Literal::Bool(false),
            Tok::Str(s) => Literal::Str(s.clone()),
            _ => return None,
        };
        self.at += 1;
        Some(l)
    }

    /// The values a pattern takes that starts with `first`: itself, or the range
    /// from it, whose end `..=` takes and `..` leaves out.
    fn values(&mut self, first: Literal) -> Values {
        let past = match self.peek() {
            Tok::DotDotEq => 0,
            Tok::DotDot => 1,
            _ => return Values::One(first),
        };
        self.at += 1;
        match (first, self.literal()) {
            (Literal::Int(lo), Some(Literal::Int(hi))) => Values::range(lo, hi - past),
            (first, _) => Values::One(first),
        }
    }

    // Statements.

    fn block(&mut self) -> Block {
        let id = Id::started(self.binder_pos());
        self.eat(&Tok::LBrace);
        let stmts = self.stmts();
        self.eat(&Tok::RBrace);
        Block { id, stmts }
    }

    /// The statements up to the brace that closes their block, or to the end of
    /// a quote.
    fn stmts(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        loop {
            if matches!(self.event(), Event::Close(_)) {
                return stmts;
            }
            match self.peek() {
                Tok::RBrace => return stmts,
                // A stray `///` inside a body is discarded, and a semicolon is an optional
                // separator.
                Tok::Doc(_) | Tok::Semi => self.at += 1,
                _ => {
                    stmts.push(self.stmt());
                    // Splice in a desugar's follow-on statements (`a[i].f = v`), in order.
                    stmts.append(&mut self.extra_stmts);
                }
            }
        }
    }

    /// Top-level module state: `let [mut] name [: Type] = init`. The
    /// initializer is required: module state has no default value.
    fn global_decl(&mut self) -> GlobalDecl {
        let line = self.line();
        self.at += 1;
        let mutable = self.eat(&Tok::Mut);
        let name = self.ident();
        let ty = self.eat(&Tok::Colon).then(|| self.type_());
        self.eat(&Tok::Eq);
        let init = self.expr();
        self.eat_semi();
        GlobalDecl {
            name,
            mutable,
            ty,
            init,
            doc: None,
            module: None,
            line,
            setting: false,
            held: None,
        }
    }

    /// Reads an `if` whose token is current. `else if` nests the
    /// chained `if` as the only statement of an else-block, with its own line.
    fn if_stmt(&mut self, line: usize) -> Stmt {
        self.at += 1;
        // `if let PAT = e { .. }`: the pattern-binding form.
        if self.eat(&Tok::Let) {
            return self.if_let_stmt(line);
        }
        let cond = self.expr();
        let then_block = self.block();
        let else_block = self.else_tail();
        Stmt::If {
            id: Id::NEW,
            cond,
            then_block,
            else_block,
            line,
        }
    }

    /// The optional `else` tail of `if` and `if let`: `else if`, `else if let`, or
    /// `else { .. }`.
    fn else_tail(&mut self) -> Option<Block> {
        if !self.eat(&Tok::Else) {
            return None;
        }
        if !matches!(self.peek(), Tok::If) {
            return Some(self.block());
        }
        let at = self.binder_pos();
        let mut nested = self.if_stmt(self.line());
        nested.starts(at);
        Some(Block {
            id: Id::started(at),
            stmts: vec![nested],
        })
    }

    /// `if let PAT = e { .. } [else ..]`; `if let` consumed.
    fn if_let_stmt(&mut self, line: usize) -> Stmt {
        let pattern = self.pattern();
        self.eat(&Tok::Eq);
        let scrutinee = self.expr();
        let then = self.counted(Self::block);
        let els = self.counted(|b| {
            b.else_tail().unwrap_or(Block {
                id: Id::NEW,
                stmts: Vec::new(),
            })
        });
        if_let(pattern, scrutinee, then, els, line, &mut self.cases)
    }

    /// What `read` reads, and the cases of the patterns in it.
    fn counted<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> (T, usize) {
        let before = self.cases;
        let read = read(self);
        (read, self.cases - before)
    }

    /// Returns a desugar's first statement and queues the rest in
    /// [`Build::extra_stmts`] for [`Build::block`] to splice in.
    fn spliced(&mut self, mut stmts: Vec<Stmt>) -> Stmt {
        let head = stmts.remove(0);
        self.extra_stmts.extend(stmts);
        head
    }

    fn ref_let_parts(&mut self) -> (Written, Expr, bool) {
        self.at += 1;
        let pat = match self.peek() {
            Tok::LParen => Written::Nested(self.payloads()),
            _ => self.pattern(),
        };
        self.eat(&Tok::Eq);
        (pat, self.expr(), self.peek() == &Tok::Else)
    }

    /// `let P = e else { .. }`: `if let P = e` over the rest of the block, whose
    /// `else` must leave it. With no `else`, one that panics with the canonical
    /// wording.
    ///
    /// `let Variant(a, b) = v` of a name `v` binds in the enclosing scope, which a
    /// projection's prologue needs: each binder is a `let` of a `match` whose
    /// default arm ([`Pattern::Other`]) panics; unused positions get unspellable
    /// `@` binders.
    fn refutable_let(&mut self, line: usize) -> Stmt {
        let (pat, scrut, has_else) = self.ref_let_parts();
        let els = has_else.then(|| {
            self.at += 1;
            self.counted(Self::block)
        });
        self.eat_semi();
        self.at += 1;
        // `let (a) = e` groups a name.
        if let Written::Nested(Pat::Bind(b)) = pat {
            return Stmt::Let {
                id: Id::NEW,
                name: b.name,
                mutable: false,
                ty: None,
                clause: None,
                value: scrut,
                line,
                col: b.col,
            };
        }
        let shape = match (&pat, pat.variant()) {
            // `let (4) = e` holds a value alone, or several.
            (_, None | Some((TUPLE, _))) => "(..)".to_string(),
            (Written::Nested(Pat::Fields(..)), Some((variant, _))) => format!("{variant} {{ .. }}"),
            (_, Some((variant, _))) => format!("{variant}(..)"),
        };
        let msg = format!("let `{shape}` did not match");
        let twice = pat.fault().is_some();
        let (variant, binds) = match (pat, &scrut) {
            (Written::Flat(v, binds, _), Expr::Var { .. })
                if els.is_none() && !twice && binds.iter().any(|b| b.name != "_") =>
            {
                (v, binds)
            }
            (pat, _) => {
                let fail = Expr::call(crate::ast::PANIC_AT, vec![Expr::str(msg)], line);
                let fail = Block {
                    id: Id::NEW,
                    stmts: vec![Stmt::expr(fail)],
                };
                let rest = self.counted(|b| Block {
                    id: Id::NEW,
                    stmts: b.stmts(),
                });
                let els = els.unwrap_or((fail, 0));
                let mut s = if_let(pat, scrut, rest, els, line, &mut self.cases);
                if let Stmt::Expr(Expr::Match { nest, .. }, _) = &mut s {
                    nest.get_or_insert_default().leaves = true;
                }
                return s;
            }
        };
        let mut stmts = Vec::new();
        for (j, b) in binds.iter().enumerate().filter(|(_, b)| b.name != "_") {
            let arm_binds: Vec<Binder> = binds
                .iter()
                .enumerate()
                .map(|(k, b)| {
                    if k == j {
                        b.clone()
                    } else {
                        Binder::synthetic("_")
                    }
                })
                .collect();
            let m = Expr::matching(
                scrut.clone(),
                vec![
                    MatchArm::new(
                        Pattern::variant(variant.clone(), arm_binds),
                        ArmBody::Expr(Expr::var(b.name.clone(), line)),
                    ),
                    MatchArm::new(
                        Pattern::Other,
                        ArmBody::Expr(Expr::call(
                            crate::ast::PANIC_AT,
                            vec![Expr::str(msg.clone())],
                            line,
                        )),
                    ),
                ],
                line,
            );
            stmts.push(Stmt::Let {
                id: Id::NEW,
                name: b.name.clone(),
                mutable: false,
                ty: None,
                clause: None,
                value: m,
                line,
                col: b.col,
            });
        }
        self.spliced(stmts)
    }

    /// A statement, starting at its first token.
    fn stmt(&mut self) -> Stmt {
        let at = self.binder_pos();
        let mut s = self.stmt_here();
        s.starts(at);
        s
    }

    fn stmt_here(&mut self) -> Stmt {
        let line = self.line();
        match self.peek() {
            Tok::Let => {
                self.at += 1;
                if self.at_rule(Kind::RefLet) {
                    return self.refutable_let(line);
                }
                let mutable = self.eat(&Tok::Mut);
                let col = self.binder_pos().1;
                let name = self.ident();
                let ty = self.eat(&Tok::Colon).then(|| self.type_());
                let clause = ty.as_ref().and_then(|_| self.rules(true));
                self.eat(&Tok::Eq);
                let value = self.expr();
                self.eat_semi();
                Stmt::Let {
                    id: Id::NEW,
                    name,
                    mutable,
                    ty,
                    clause,
                    value,
                    line,
                    col,
                }
            }
            Tok::Return => {
                self.at += 1;
                // No value at `;`, `}` or EOF: a bare `return`.
                let value = self.at_rule(Kind::Expr).then(|| self.expr());
                self.eat_semi();
                Stmt::Return {
                    id: Id::NEW,
                    value,
                    line,
                }
            }
            Tok::Break => {
                self.at += 1;
                self.eat_semi();
                Stmt::Break { id: Id::NEW, line }
            }
            Tok::Continue => {
                self.at += 1;
                self.eat_semi();
                Stmt::Continue { id: Id::NEW, line }
            }
            Tok::If => self.if_stmt(line),
            Tok::While => {
                self.at += 1;
                // `while let PAT = e { body }` desugars to
                // `while true { if let PAT = e { body } else { break } }`.
                if self.eat(&Tok::Let) {
                    let pattern = self.pattern();
                    self.eat(&Tok::Eq);
                    let scrutinee = self.expr();
                    let body = self.counted(Self::block);
                    let brk = Block {
                        id: Id::NEW,
                        stmts: vec![Stmt::Break { id: Id::NEW, line }],
                    };
                    let turn = if_let(pattern, scrutinee, body, (brk, 0), line, &mut self.cases);
                    return Stmt::While {
                        id: Id::NEW,
                        cond: Expr::Bool(true, Id::NEW),
                        invariant: None,
                        body: Block {
                            id: Id::NEW,
                            stmts: vec![turn],
                        },
                        line,
                    };
                }
                let cond = self.expr();
                let invariant = self.loop_rules();
                let body = self.block();
                Stmt::While {
                    id: Id::NEW,
                    cond,
                    invariant,
                    body,
                    line,
                }
            }
            _ if matches!(self.peek(), Tok::For) || self.at_await_for() => {
                let awaits = self.eat_word("await");
                self.at += 1;
                let (bound, parts) = self.binding();
                let (var, col) = (bound.name, bound.col);
                self.eat(&Tok::In);
                // `for x in consume xs`: `consume` counts only when an identifier
                // follows, so `for x in consume(y)` stays a call.
                let turns = match self.eat_word("consume") {
                    true => Turns::Consume,
                    false => Turns::Borrow,
                };
                let mut iter = self.expr();
                if self.eat(&Tok::DotDot) {
                    let at = iter.start();
                    iter = Expr::Binary {
                        op: BinOp::Range,
                        lhs: Box::new(iter),
                        rhs: Box::new(self.expr()),
                        line,
                        id: Id::NEW,
                    };
                    iter.starts(at);
                    iter.ends(self.last_end());
                }
                let body = self.counted(Self::block);
                let body = match parts {
                    None => body.0,
                    Some(pat) => self.parted(&var, pat, body, line),
                };
                Stmt::ForIn {
                    id: Id::NEW,
                    var,
                    iter,
                    body,
                    line,
                    turns,
                    awaits,
                    col,
                }
            }
            _ if self.at_word("parallel") || self.at_await_parallel() => {
                let awaits = self.eat_word("await");
                self.at += 1;
                let col = self.col();
                let var = self.ident();
                self.eat(&Tok::In);
                let iter = self.expr();
                let body = self.counted(Self::block).0;
                if awaits {
                    let mut lands = Expr::call(crate::loader::TURNS_LANDED, Vec::new(), line);
                    if let Expr::Call { mark, .. } = &mut lands {
                        *mark = Mark::Await;
                    }
                    self.extra_stmts.push(Stmt::Expr(lands, Id::NEW));
                }
                Stmt::ForIn {
                    id: Id::NEW,
                    var,
                    iter,
                    body,
                    line,
                    turns: Turns::AtOnce,
                    awaits,
                    col,
                }
            }
            Tok::Region => {
                self.at += 1;
                let from = self.eat(&Tok::In).then(|| self.expr());
                let body = self.block();
                let opens = |f: &str, a: Expr| {
                    Some(Box::new(Stmt::Expr(Expr::call(f, vec![a], line), Id::NEW)))
                };
                match from {
                    Some(a) if self.eat(&Tok::Else) => {
                        let open = opens(crate::loader::PLACES_OPEN_ELSE, a);
                        crate::attempt::undone(open, body, self.block(), line, &mut self.cases)
                    }
                    from => Stmt::Region {
                        id: Id::NEW,
                        open: from.and_then(|a| opens(crate::loader::PLACES_OPEN, a)),
                        body,
                        line,
                    },
                }
            }
            // `drop name`: reclaim a heap value explicitly. It consumes `name`.
            Tok::Drop => {
                self.at += 1;
                let id = self.spelled();
                let name = self.ident();
                self.eat_semi();
                Stmt::Drop { id, name, line }
            }
            Tok::Ident(_) | Tok::Vself => {
                let id = self.spelled();
                let name = match self.advance() {
                    Tok::Ident(name) => name.into(),
                    _ => "self".to_string(),
                };
                let op = self.store_op();
                let value = self.expr();
                let value = match op {
                    Some(op) => {
                        let read = Expr::Var {
                            name: name.clone(),
                            line,
                            id,
                        };
                        applied(op, read, value, line)
                    }
                    None => value,
                };
                self.eat_semi();
                Stmt::Assign {
                    id,
                    name,
                    value,
                    line,
                }
            }
            _ => self.expr_stmt(line),
        }
    }

    /// `a.f = v`, `a[i] = v`, `a.b[i].f = v`: `postfix` read `a[i]` as `@at(a, i)`; a
    /// `=` the grammar let through makes the place a store target. Otherwise the
    /// expression's value is [`discarded`].
    fn expr_stmt(&mut self, line: usize) -> Stmt {
        let mut e = self.expr();
        let stores = matches!(self.peek(), Tok::Eq) || stored_op(self.peek()).is_some();
        if stores {
            let op = self.store_op();
            let mut once = Vec::new();
            if op.is_some() {
                let place = match or_default(&e).is_some() {
                    true => e.as_or_default_mut().expect("read just above"),
                    false => &mut e,
                };
                hoist_operands(place, false, line, &mut once);
            }
            let place = or_default(&e).unwrap_or(&e);
            let Some((id, name, base, leaf)) = store_target(place) else {
                unreachable!("the recognizer lets a store through after a place")
            };
            let value = self.expr();
            self.eat_semi();
            let value = match op {
                Some(op) => applied(op, e, value, line),
                None => value,
            };
            let store = Stmt::Store {
                id,
                name,
                base,
                leaf,
                value,
                line,
            };
            return self.after(once, store);
        }
        self.eat_semi();
        let mut once = Vec::new();
        let last = discarded(e, line, &mut once);
        self.after(once, last)
    }

    /// The first of `once` then `last`, which one source statement reads as;
    /// the block takes the rest after it.
    fn after(&mut self, mut once: Vec<Stmt>, last: Stmt) -> Stmt {
        if once.is_empty() {
            return last;
        }
        self.extra_stmts.extend(once.drain(1..));
        self.extra_stmts.push(last);
        once.remove(0)
    }

    /// A store's token: `None` for `=`, or the operator of `a += b`.
    fn store_op(&mut self) -> Option<BinOp> {
        let op = stored_op(self.peek());
        self.at += 1;
        op
    }

    // Expressions.

    /// One level of the grammar's `climb`: an operand, then each operator at that
    /// level or tighter with its right side. `a ?? b ?? c` is `a ?? (b ?? c)`,
    /// because the climb recurses at `??`'s own level; the left reading cannot
    /// typecheck, because `a ?? b` yields an unwrapped `T`.
    fn expr(&mut self) -> Expr {
        self.at += 1;
        // A binary node starts at its first token, the `(` of a parenthesized left operand.
        let at = self.binder_pos();
        let mut lhs = self.unary();
        while !matches!(self.event(), Event::Close(_)) {
            let line = self.line();
            let op = binop(self.peek());
            self.at += 1;
            let rhs = self.expr();
            if let Some(op) = op.filter(|op| self.chains(*op)) {
                lhs = self.chain(lhs, op, rhs, line);
                lhs.starts(at);
                lhs.ends(self.last_end());
                continue;
            }
            lhs = match op {
                Some(op) => Expr::Binary {
                    id: Id::NEW,
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                    line,
                },
                None => Self::nullish(lhs, rhs, line),
            };
            lhs.starts(at);
            lhs.ends(self.last_end());
        }
        self.at += 1;
        lhs
    }

    /// Whether the comparison `op` goes on: `a < b <= c`, where both turn the same way.
    fn chains(&self, op: BinOp) -> bool {
        let rises = |op| match op {
            BinOp::Lt | BinOp::LtEq => Some(true),
            BinOp::Gt | BinOp::GtEq => Some(false),
            _ => None,
        };
        let next = match self.event() {
            Event::Close(_) => None,
            _ => binop(self.peek()),
        };
        rises(op).is_some() && next.and_then(rises) == rises(op)
    }

    /// `a < b < c` from its first comparison on: `a < b && b < c`, where `b` is read once.
    /// A middle that computes is bound before both comparisons, by a `match` on a tuple of
    /// one part, since an operator may be a type's own; a place reads the same twice.
    fn chain(&mut self, first: Expr, op: BinOp, middle: Expr, line: usize) -> Expr {
        let (mut ops, mut of) = (vec![(op, line)], vec![first, middle]);
        while self.chains(op) {
            let line = self.line();
            ops.extend(binop(self.peek()).map(|op| (op, line)));
            self.at += 1;
            of.push(self.expr());
        }
        let bound = |k: usize, e: Expr, body: Expr, line: usize| {
            let name = Pattern::variant(TUPLE, vec![Binder::synthetic(link(k))]);
            let arm = MatchArm::new(name, ArmBody::Expr(body));
            Expr::matching(Expr::tuple(vec![owned(e)], line), vec![arm], line)
        };
        // Each operand after the first needs the one before it evaluated, so an operand is
        // bound where the one after it is.
        let last = of.len() - 1;
        let calls: Vec<bool> = of.iter().map(|e| !self.in_rule && !rereads(e)).collect();
        let binds = |k: usize, e: &Expr| {
            k < last && (k > 0 && calls[k] || calls[k + 1] && k + 1 < last && !constant(e))
        };
        let names: Vec<bool> = of.iter().enumerate().map(|(k, e)| binds(k, e)).collect();
        let read = |k: usize| match names[k] {
            true => Expr::var(link(k), ops[k.min(last - 1)].1),
            false => of[k].clone(),
        };
        let mut all = None;
        for k in (0..last).rev() {
            let (op, line) = ops[k];
            let mut pair = Expr::Binary {
                id: Id::NEW,
                op,
                lhs: Box::new(read(k)),
                rhs: Box::new(read(k + 1)),
                line,
            };
            pair.starts(of[k].start());
            pair.ends(of[k + 1].end());
            let rest = match all.take() {
                Some(rest) => Expr::Binary {
                    id: Id::NEW,
                    op: BinOp::And,
                    lhs: Box::new(pair),
                    rhs: Box::new(rest),
                    line,
                },
                None => pair,
            };
            all = Some(match names[k + 1] {
                true => bound(k + 1, of[k + 1].clone(), rest, line),
                false => rest,
            });
        }
        let all = all.expect("a chain compares twice");
        match names[0] {
            true => bound(0, of[0].clone(), all, line),
            false => all,
        }
    }

    /// Desugars `a ?? b` to a `match` on the two type-agnostic patterns,
    /// so `a` may be an `Option` or a `Result`. The `@` binders cannot collide, and
    /// nesting shadows harmlessly because only the `Success` arm reads one.
    fn nullish(lhs: Expr, rhs: Expr, line: usize) -> Expr {
        Expr::matching(
            lhs,
            vec![
                MatchArm::new(
                    Pattern::Success(Binder::synthetic(Expr::KEPT)),
                    ArmBody::Expr(Expr::var(Expr::KEPT, line)),
                ),
                MatchArm::new(
                    Pattern::Failure(Binder::synthetic("@e")),
                    ArmBody::Expr(rhs),
                ),
            ],
            line,
        )
    }

    /// An operand, starting at its first token.
    fn unary(&mut self) -> Expr {
        let at = self.binder_pos();
        let mut e = self.unary_here();
        e.starts(at);
        e.ends(self.last_end());
        e
    }

    fn unary_here(&mut self) -> Expr {
        let line = self.line();
        // `consume place`: the take. `await f(..)` marks a waiting call, and it marks
        // the call under any `?` after it: `await f(x)?` is `(await f(x))?`. `fork f(..)`
        // marks the call it starts, and only a call: `fork f(x)?` is no call.
        if let Event::Word(_) = self.event() {
            if self.at_word("consume") {
                let id = self.spelled();
                self.at += 1;
                return Expr::Consume {
                    id,
                    place: Box::new(self.postfix()),
                    line,
                };
            }
            if self.at_word("await") {
                self.at += 1;
                let mut e = self.postfix();
                let mut at = &mut e;
                while let Expr::Try { expr, .. } = at {
                    at = &mut **expr;
                }
                if let Expr::Call { mark, .. } = at {
                    *mark = Mark::Await;
                }
                return e;
            }
            if self.at_word("fork") {
                self.at += 1;
                let mut e = self.postfix();
                if let Expr::Call { mark, .. } = &mut e {
                    *mark = Mark::Fork;
                }
                return e;
            }
        }
        let op = match self.peek() {
            Tok::Minus => UnOp::Neg,
            Tok::Bang => UnOp::Not,
            Tok::Tilde => UnOp::BitNot,
            _ => return self.postfix(),
        };
        self.at += 1;
        Expr::Unary {
            id: Id::NEW,
            op,
            expr: Box::new(self.unary()),
            line,
        }
    }

    /// Postfix `?`, `.field`, `.name(..)`, `::P.name(..)` and `[i]`, binding tighter than unary and
    /// binary operators.
    fn postfix(&mut self) -> Expr {
        let at = self.binder_pos();
        let mut e = self.primary();
        loop {
            e.starts(at);
            e.ends(self.last_end());
            let line = match self.peek() {
                Tok::Question | Tok::Dot | Tok::LBracket | Tok::ColonColon => self.line(),
                _ => return e,
            };
            e = self.postfix_step(e, line);
        }
    }

    /// One postfix link over `e`, its token here, on line `line`.
    fn postfix_step(&mut self, e: Expr, line: usize) -> Expr {
        match self.advance() {
            Tok::Question => Expr::Try {
                id: Id::NEW,
                expr: Box::new(e),
                line,
            },
            Tok::ColonColon => {
                let protocol = self.ident();
                self.at += 1;
                let id = match self.line() == line {
                    true => self.spelled(),
                    false => Id::NEW,
                };
                let name = self.ident();
                self.at += 1;
                let mut args = vec![e];
                let given = self.args_to_paren(&mut args);
                Expr::Call {
                    id,
                    form: CallForm::Protocol(protocol.into()),
                    given,
                    mark: Mark::Plain,
                    name,
                    args,
                    type_args: Vec::new(),
                    line,
                }
            }
            Tok::Dot => {
                // A name on another line than its dot has no column a fix can use.
                let id = match self.line() == line {
                    true => self.spelled(),
                    false => Id::NEW,
                };
                if let Tok::Int(n) = *self.peek() {
                    self.at += 1;
                    return Expr::Field {
                        id,
                        expr: Box::new(e),
                        field: n.to_string(),
                        line,
                    };
                }
                let name = self.ident();
                let type_args = self.type_args();
                if !self.eat(&Tok::LParen) {
                    return Expr::Field {
                        id,
                        expr: Box::new(e),
                        field: name,
                        line,
                    };
                }
                // `recv.name(args)` is sugar for `name(recv, args)`.
                let mut args = vec![e];
                let given = self.args_to_paren(&mut args);
                // A method-form builtin ([`crate::prelude::Builtin::method`]) maps to its
                // internal name unless the module answers to the spelling. Only a call
                // written `recv.m(..)` asks: a node the sugar makes (`a[i]` is `@at`, a hole
                // is `@str`) is the builtin in every module.
                //
                // `wrote` keeps the written name for the type-name arm below, so
                // `Simd<Bool, 4>.anyTrue(m)` reports what the program wrote, not `@anyTrue`.
                let wrote = name.clone();
                let name = match crate::prelude::method_builtin(&name) {
                    Some(internal) if !self.answers.contains(&name) => internal.to_string(),
                    _ => name,
                };
                // `Simd.min(a, b)`: the receiver is a type name, dropped here. The
                // functions live on the type name because a value-receiver method name is a
                // global rename in the table above, and `min`, `max` and `abs` are `std/math`
                // exports: `math.min(a, b)` arrives here in the same shape.
                let n = args.len() - 1;
                let name = vector_fn(&mut args, &wrote).unwrap_or(name);
                // `T.unit()` calls the static member of a type or constructor parameter's
                // bound, so it keeps the written name.
                let (form, name) = match args.first() {
                    Some(Expr::Var { name: f, .. }) if self.consts.has(f, true) => {
                        let Expr::Var { name: f, .. } = args.remove(0) else {
                            unreachable!("matched as a variable above")
                        };
                        (CallForm::Static(f), wrote)
                    }
                    _ if args.len() > n => (CallForm::Method, name),
                    _ => (CallForm::Plain, name),
                };
                Expr::Call {
                    id,
                    form,
                    given,
                    mark: Mark::Plain,
                    name,
                    args,
                    type_args,
                    line,
                }
            }
            _ => {
                // `recv[i]` is sugar for the bounds-checked `@at(recv, i)`.
                let idx = self.expr();
                // The `]`'s column: a `.copy()` fix lands after it.
                let id = match self.line() == line {
                    true => self.spelled(),
                    false => Id::NEW,
                };
                self.at += 1;
                Expr::Call {
                    name: "@at".to_string(),
                    args: vec![e, idx],
                    form: CallForm::Plain,
                    given: Given::InOrder,
                    mark: Mark::Plain,
                    type_args: Vec::new(),
                    line,
                    id,
                }
            }
        }
    }

    /// The name a `for` or a lambda binds. A pattern there is of a value with a name
    /// of its own, which the body takes apart ([`Build::parted`]).
    fn binding(&mut self) -> (Binder, Option<Pat>) {
        let dotted = matches!(self.peek_next(), Tok::Dot | Tok::LBrace);
        if self.peek() != &Tok::LParen && !dotted {
            return (self.binder(), None);
        }
        let (line, col) = self.binder_pos();
        match self.payload() {
            Pat::Bind(b) => (b, None),
            pat => {
                let mut whole = Binder::synthetic(format!("@{line}_{col}"));
                (whole.line, whole.col) = (line, col);
                (whole, Some(pat))
            }
        }
    }

    /// The body `body` under the names `pat` binds in the value `whole`. The pattern
    /// has no other arm, so one that may not match is refused.
    fn parted(&mut self, whole: &str, pat: Pat, body: (Block, usize), line: usize) -> Block {
        let mut arms = patterns::Arms::with_capacity(1);
        arms.push(Written::Nested(pat), ArmBody::Block(body.0), body.1);
        let (arms, nest) = arms.finish(None, line, &mut self.cases);
        let m = Expr::Match {
            id: Id::NEW,
            scrutinee: Box::new(Expr::var(whole, line)),
            arms,
            stmt_pos: true,
            nest,
            line,
        };
        let mut stmts = Vec::new();
        let taken = discarded(m, line, &mut stmts);
        stmts.push(taken);
        Block { id: Id::NEW, stmts }
    }

    fn lambda_param(&mut self) -> (crate::ast::LambdaParam, Option<Pat>) {
        let (binder, parts) = self.binding();
        let ty = self.eat(&Tok::Colon).then(|| self.type_());
        (crate::ast::LambdaParam { binder, ty }, parts)
    }

    fn lambda(&mut self, line: usize) -> Expr {
        self.at += 1;
        let col = self.col();
        let params = match self.eat(&Tok::LParen) {
            true => {
                let mut out = Vec::new();
                self.list_to(&Tok::RParen, |b| out.push(b.lambda_param()));
                out
            }
            false => vec![self.lambda_param()],
        };
        self.eat(&Tok::Arrow);
        let (mut body, cases) = self.counted(|b| match b.peek() {
            Tok::LBrace => LambdaBody::Block(b.block()),
            _ => LambdaBody::Expr(Box::new(b.expr())),
        });
        self.at += 1;
        let (params, parts): (Vec<_>, Vec<_>) = params.into_iter().unzip();
        for (p, pat) in params.iter().zip(parts).rev() {
            let Some(pat) = pat else { continue };
            body = match body {
                LambdaBody::Block(b) => {
                    LambdaBody::Block(self.parted(&p.name, pat, (b, cases), line))
                }
                LambdaBody::Expr(e) => {
                    let mut arms = patterns::Arms::with_capacity(1);
                    arms.push(Written::Nested(pat), ArmBody::Expr(*e), cases);
                    let (arms, nest) = arms.finish(None, line, &mut self.cases);
                    let whole = Expr::var(p.name.clone(), line);
                    let mut m = Expr::matching(whole, arms, line);
                    if let Expr::Match { nest: n, .. } = &mut m {
                        *n = nest;
                    }
                    LambdaBody::Expr(Box::new(m))
                }
            };
        }
        Expr::Lambda {
            id: Id::NEW,
            params,
            body,
            line,
            col,
        }
    }

    fn primary(&mut self) -> Expr {
        let first = self.token();
        let (line, col) = (first.line, first.col);
        let spelled = Id::at(col);
        match self.event() {
            Event::Open(Kind::Lambda, _) => return self.lambda(line),
            // `ns.Type { .. }`: a `Field` followed by `{` has no other reading, so the head
            // is a bare namespace identifier. The name rides as `"ns.Type"`; the loader
            // checks `ns` and rewrites it to the resolved declaration.
            Event::Open(Kind::NsStruct, _) => {
                self.at += 1;
                while self.eat(&Tok::LParen) {}
                let ns = match self.advance() {
                    Tok::Ident(name) => name.into(),
                    _ => "self".to_string(),
                };
                while self.eat(&Tok::RParen) {}
                let dot = self.line();
                self.at += 1;
                let name = self.ident();
                let e = self.struct_lit(format!("{ns}.{name}"), dot);
                self.at += 1;
                return e;
            }
            Event::Open(Kind::Tagged, _) => {
                self.at += 1;
                let tag = self.ident();
                let (parts, exprs) = match self.advance() {
                    Tok::TemplateStr { parts, exprs } => (parts, exprs),
                    Tok::Str(s) => (vec![s], Vec::new()),
                    _ => unreachable!("`tagged` is a string"),
                };
                let e = self.tagged_template(tag, parts, &exprs, line);
                self.at += 1;
                return e;
            }
            _ => {}
        }
        if self.at_word("forall") {
            self.at += 1;
            let var = self.ident();
            self.eat(&Tok::Colon);
            let ty = self.type_();
            self.eat(&Tok::Comma);
            let body = Box::new(self.expr());
            return Expr::Forall {
                var,
                ty,
                body,
                line,
                id: Id::NEW,
            };
        }
        if self.at_word("all") || self.at_word("any") {
            let any = self.at_word("any");
            self.at += 1;
            self.eat(&Tok::LParen);
            let var = self.ident();
            self.eat(&Tok::In);
            let lo = Box::new(self.expr());
            self.eat(&Tok::DotDot);
            let hi = Box::new(self.expr());
            self.eat(&Tok::Comma);
            let body = Box::new(self.expr());
            self.eat(&Tok::RParen);
            return Expr::Bounded {
                any,
                var,
                lo,
                hi,
                body,
                line,
                id: Id::NEW,
            };
        }
        let word = matches!(self.event(), Event::Word(_));
        match self.advance() {
            Tok::Int(v) => Expr::int(v),
            Tok::Byte(v) => Expr::Byte(v, Id::NEW),
            Tok::Float(v) => Expr::Float(v, Id::NEW),
            Tok::Str(s) => Expr::str(s),
            Tok::Vself => Expr::var("self", line),
            Tok::TemplateStr { parts, exprs } => self.template(parts, &exprs, line),
            Tok::True => Expr::Bool(true, Id::NEW),
            Tok::False => Expr::Bool(false, Id::NEW),
            Tok::LParen => {
                let mut parts = Vec::new();
                self.exprs_to_paren(&mut parts);
                match parts.len() {
                    1 => parts.remove(0),
                    _ => Expr::tuple(parts, line),
                }
            }
            Tok::LBracket => self.array_literal(line),
            Tok::Match => self.match_expr(line),
            // An `if` in expression position; `stmt` reads the statement form earlier.
            Tok::If => self.if_expr(line),
            Tok::Ident(_) if word => match self.advance() {
                Tok::Str(s) => self.code_quote(&[s], &[], line, col),
                Tok::TemplateStr { parts, exprs } => self.code_quote(&parts, &exprs, line, col),
                other => unreachable!("a tag's string is {other:?}"),
            },
            Tok::Ident(name) => self.ident_expr(name.into(), line, spelled),
            other => unreachable!("the grammar's primary is {other:?}"),
        }
    }

    /// An array literal `[a, b, c]`, or a map literal `[:]` / `["k": v]`, the
    /// bracket consumed. A `:` after the first element marks a map.
    fn array_literal(&mut self, line: usize) -> Expr {
        let e = self.bracketed(line);
        if let Expr::MapLit { .. } = e {
            self.heads.insert(Intrinsic::Map.name());
        }
        e
    }

    fn bracketed(&mut self, line: usize) -> Expr {
        // `[:]`: the empty map; its value type comes from the expected `Map` type.
        if self.eat(&Tok::Colon) {
            self.at += 1;
            return Expr::MapLit {
                id: Id::NEW,
                entries: Vec::new(),
                line,
            };
        }
        let mut elems = Vec::new();
        if !self.eat(&Tok::RBracket) {
            let first = self.expr();
            if self.eat(&Tok::Colon) {
                let first_val = self.expr();
                self.keyed |= !matches!(first, Expr::Int(..) | Expr::Str(..));
                let mut entries = vec![(first, first_val)];
                while !self.eat(&Tok::RBracket) {
                    self.eat(&Tok::Comma);
                    if self.eat(&Tok::RBracket) {
                        break;
                    }
                    let k = self.expr();
                    self.eat(&Tok::Colon);
                    let v = self.expr();
                    entries.push((k, v));
                }
                return Expr::MapLit {
                    id: Id::NEW,
                    entries,
                    line,
                };
            }
            elems.push(first);
            self.eat(&Tok::Comma);
            self.list_to(&Tok::RBracket, |b| elems.push(b.expr()));
        }
        Expr::ArrayLit {
            id: Id::NEW,
            elems,
            line,
        }
    }

    /// The type arguments written here, `<A, B>`; none where no `<` opens them.
    fn type_args(&mut self) -> Vec<Arg> {
        let mut type_args = Vec::new();
        if self.at_rule(Kind::TypeArgs) {
            self.at += 2;
            loop {
                type_args.push(self.type_arg());
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.at += 2;
        }
        type_args
    }

    /// A name and what the grammar matched after it: a `?(`-path, type arguments,
    /// a call, or a struct literal.
    fn ident_expr(&mut self, mut name: String, line: usize, spelled: Id) -> Expr {
        // `Name?(args)`, and `ns.Name?(args)`, whose dotted path folds into `name`
        // like a dotted type.
        while self.at_rule(Kind::Folded) {
            self.at += 2;
            name = format!("{name}.{}", self.ident());
            self.at += 1;
        }
        let fallible = self.at_rule(Kind::Fallible);
        if fallible {
            self.at += 3;
        }
        let type_args = self.type_args();
        // `Box<Int64, 4>.of(xs)`: the type is the receiver, as in `Box.of(xs)`,
        // and its arguments go first in the call's.
        let of = (!type_args.is_empty() && self.at_rule(Kind::Folded)).then(|| {
            self.at += 2;
            let id = self.spelled();
            let member = self.ident();
            self.at += 1;
            let ty = Expr::Var {
                id: spelled,
                name: std::mem::replace(&mut name, member),
                line,
            };
            (id, ty)
        });
        // `Index<xs>?(i)`: the arguments of a value type, then `?`.
        let fallible = fallible || self.at_rule(Kind::Fallible);
        if self.at_rule(Kind::Fallible) {
            self.at += 3;
        }
        if self.eat(&Tok::LParen) {
            let (id, form, mut args) = match of {
                Some((id, ty)) => (id, CallForm::Method, vec![ty]),
                None => (spelled, CallForm::Plain, Vec::new()),
            };
            let given = self.args_to_paren(&mut args);
            let (form, name) = match vector_fn(&mut args, &name) {
                Some(name) => (CallForm::Plain, name),
                None => (form, name),
            };
            let sized = (form == CallForm::Plain && !fallible && self.sizes(&name))
                .then(|| crate::types::sized_name(&name, &type_args));
            let (mut name, type_args) = sized.flatten().unwrap_or((name, type_args));
            return if fallible {
                Expr::TryConstruct {
                    id: Id::NEW,
                    name,
                    type_args,
                    args,
                    line,
                }
            } else {
                if let (true, Some(w)) = (self.in_clause, crate::core::check::word(&name)) {
                    name = w.to_string();
                    self.words.push((line, spelled.col()));
                }
                Expr::Call {
                    id,
                    form,
                    given,
                    mark: Mark::Plain,
                    name,
                    args,
                    type_args,
                    line,
                }
            };
        }
        if matches!(self.peek(), Tok::LBrace) {
            return self.struct_lit(name, line);
        }
        Expr::Var {
            id: spelled,
            name,
            line,
        }
    }

    /// Reads the next hole: the run the recognizer kept for it, as a hole of this
    /// read. The aliases carry into it, as a hole names the enclosing type names.
    fn hole(&mut self) -> Expr {
        let Event::Hole(k) = self.event() else {
            unreachable!("a hole's run follows its string")
        };
        self.at += 1;
        let k = k as usize;
        match &mut self.src {
            Src::Read(_, holes) => {
                let run = &holes[k];
                let src = Src::Read(&run.toks, &run.holes);
                self.hole_expr(src, &run.events)
            }
            Src::Take(_, holes) => {
                let mut run = std::mem::take(&mut holes[k]);
                let src = Src::Take(&mut run.toks, &mut run.holes);
                self.hole_expr(src, &run.events)
            }
        }
    }

    fn hole_expr(&mut self, src: Src<'_>, events: &[Event]) -> Expr {
        let mut sub = Build {
            src,
            events,
            at: 0,
            answers: self.answers,
            aliases: std::mem::take(&mut self.aliases),
            field_preds: None,
            in_clause: false,
            in_rule: false,
            member_anns: Vec::new(),
            defaults: Vec::new(),
            member_docs: Vec::new(),
            member_private: Default::default(),
            extra_stmts: Vec::new(),
            cases: 0,
            consts: std::mem::take(&mut self.consts),
            keyed: self.keyed,
            args: Vec::new(),
            anys: std::mem::take(&mut self.anys),
            heads: std::mem::take(&mut self.heads),
            words: Vec::new(),
        };
        let e = sub.expr();
        self.keyed = sub.keyed;
        self.anys = std::mem::take(&mut sub.anys);
        self.heads = std::mem::take(&mut sub.heads);
        self.aliases = sub.aliases;
        self.consts = sub.consts;
        e
    }

    /// Desugars an untagged interpolated string `"a\{e}b"` into one `@concat`
    /// of its pieces in written order, each hole an `@str`; a lone piece is
    /// that piece. `parts.len() == exprs.len() + 1`.
    /// Each `@str` spans its hole, `\{` to `}`, and the `@concat` the whole literal, which
    /// the parser just consumed.
    fn template(&mut self, mut parts: Vec<String>, exprs: &[Hole], line: usize) -> Expr {
        let (start, end) = (self.last_start(), self.last_end());
        let mut pieces: Vec<Expr> = Vec::new();
        if !parts[0].is_empty() {
            pieces.push(Expr::str(std::mem::take(&mut parts[0])));
        }
        for (k, h) in exprs.iter().enumerate() {
            let e = self.hole();
            // `@str` and `@concat` are unlexable, so a user call to `str` or `concat`
            // gets the migration hint. The loader's `mentions_runtime` reads a
            // template as a mention of `@str`.
            let mut s = Expr::call("@str", vec![e], line);
            s.starts((h.line, h.col - 2));
            s.ends(h.end());
            pieces.push(s);
            if !parts[k + 1].is_empty() {
                pieces.push(Expr::str(std::mem::take(&mut parts[k + 1])));
            }
        }
        // A lone piece is already a `String`.
        let pieces = match <[Expr; 1]>::try_from(pieces) {
            Ok([lone]) => return lone,
            Err(pieces) => pieces,
        };
        let mut join = Expr::call("@concat", pieces, line);
        join.starts(start);
        join.ends(end);
        join
    }

    /// Desugars a tagged template `tag"a\{e}b"` into
    /// `tag(list([parts..]), list([value(e)..]))`, each value boxed in the built-in
    /// `Value`, or in the tag's own type (`ctor::tag_holes`). With no hole the
    /// second list is `[]`, which takes its type from the tag.
    fn tagged_template(
        &mut self,
        tag: String,
        parts: Vec<String>,
        exprs: &[Hole],
        line: usize,
    ) -> Expr {
        let parts_lit = Expr::ArrayLit {
            id: Id::NEW,
            elems: parts.into_iter().map(Expr::str).collect(),
            line,
        };
        let mut values = Vec::new();
        for _ in exprs {
            let e = self.hole();
            values.push(Expr::call(crate::ast::TAG_VALUE, vec![e], line));
        }
        let values_lit = Expr::ArrayLit {
            id: Id::NEW,
            elems: values,
            line,
        };
        // `@list` is unlexable, like `@str`.
        let wrap = |e: Expr| match &e {
            Expr::ArrayLit { elems, .. } if elems.is_empty() => e,
            _ => Expr::call("@list", vec![e], line),
        };
        // The built-in `template` tag yields the `Template` record; any other tag is a
        // call `tag(parts, values)`.
        if tag == "template" {
            return Expr::StructLit {
                id: Id::NEW,
                alias: None,
                name: "Template".to_string(),
                fields: vec![
                    ("parts".to_string(), wrap(parts_lit)),
                    ("values".to_string(), wrap(values_lit)),
                ],
                line,
            };
        }
        Expr::call(tag, vec![wrap(parts_lit), wrap(values_lit)], line)
    }

    /// Desugars a `vyrn"..."` code quote into a `Code` expression: one call,
    /// [`crate::ast::QUOTE`]. The parts are a skeleton the recognizer validated, and
    /// the holes are structural splices, not boxed `Value`s.
    fn code_quote(&mut self, parts: &[String], exprs: &[Hole], line: usize, col: usize) -> Expr {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        // Every part, empty ones too, with where it starts in this file; the
        // loader adds the module's key, the parts' author. The first part
        // starts after `vyrn"`, so a triple quote's first column is two short;
        // each later part starts after its hole's `}`.
        let int = |n: usize| Expr::int(n as i64);
        let mut args = vec![int(parts.len())];
        let mut at = (line, col + 5);
        // The text of the line the next hole sits on, up to the hole; an
        // earlier hole on the line stands as `x`.
        let mut so_far = String::new();
        for (i, part) in parts.iter().enumerate() {
            args.extend([Expr::str(part), int(at.0), int(at.1)]);
            match part.rfind('\n') {
                Some(nl) => so_far = part[nl + 1..].to_string(),
                None => so_far.push_str(part),
            }
            if let Some(hole) = exprs.get(i) {
                let before = part.chars().next_back().is_some_and(word);
                let after = parts[i + 1].chars().next().is_some_and(word);
                let value = self.hole();
                // `\{` before the hole's source and `}` after it, for a refusal.
                let len = hole.src.chars().count();
                args.extend([
                    value,
                    int((before || after) as usize),
                    Expr::str(continuation(&so_far)),
                    int(hole.line),
                    int(hole.col.saturating_sub(2)),
                    int(hole.col + len),
                ]);
                at = hole
                    .src
                    .chars()
                    .fold((hole.line, hole.col), |(l, c), ch| match ch {
                        '\n' => (l + 1, 1),
                        _ => (l, c + 1),
                    });
                at.1 += 1;
                so_far.push('x');
            }
        }
        Expr::call(crate::ast::QUOTE, args, line)
    }

    /// `match scrutinee { pattern => expr, ... }`; `match` consumed.
    fn match_expr(&mut self, line: usize) -> Expr {
        let scrutinee = self.expr();
        self.eat(&Tok::LBrace);
        let mut arms = patterns::Arms::with_capacity(0);
        self.list_to(&Tok::RBrace, |b| {
            let pat = b.pattern();
            b.eat(&Tok::FatArrow);
            // `pat => { stmts }` is a block arm: a bare `{` starts no
            // expression, so the brace decides. The checker allows one only in statement
            // position. A block arm needs no comma.
            let (body, cases) = b.counted(|b| match b.peek() {
                Tok::LBrace => ArmBody::Block(b.block()),
                _ => ArmBody::Expr(b.expr()),
            });
            arms.push(pat, body, cases);
        });
        let (arms, nest) = arms.finish(None, line, &mut self.cases);
        Expr::Match {
            id: Id::NEW,
            scrutinee: Box::new(scrutinee),
            arms,
            stmt_pos: false,
            nest,
            line,
        }
    }

    /// `if cond { expr } else { expr }` in expression position; `if` consumed. Each
    /// branch is one expression, and `else if` nests as `else_branch`. A missing
    /// `else` is `None`, which the checker refuses by the totality rule.
    fn if_expr(&mut self, line: usize) -> Expr {
        let cond = self.expr();
        let then_branch = self.if_branch();
        let else_branch = self.eat(&Tok::Else).then(|| {
            // `else if` nests an expression-`if` with its own line, as in `if_stmt`.
            Box::new(match self.peek() {
                Tok::If => {
                    let else_line = self.line();
                    self.at += 1;
                    self.if_expr(else_line)
                }
                _ => self.if_branch(),
            })
        });
        Expr::IfExpr {
            id: Id::NEW,
            cond: Box::new(cond),
            then_branch: Box::new(then_branch),
            else_branch,
            line,
        }
    }

    /// One `{ expr }` branch of an expression-`if`: exactly one expression.
    fn if_branch(&mut self) -> Expr {
        self.at += 1;
        let e = self.expr();
        self.at += 1;
        e
    }

    /// `Name { field: expr, ... }`; the name consumed.
    fn struct_lit(&mut self, name: String, line: usize) -> Expr {
        self.eat(&Tok::LBrace);
        let mut fields = Vec::new();
        self.list_to(&Tok::RBrace, |b| {
            let fname = b.ident();
            b.eat(&Tok::Colon);
            fields.push((fname, b.expr()));
        });
        Expr::StructLit {
            id: Id::NEW,
            alias: None,
            name,
            fields,
            line,
        }
    }

    /// Every identifier is a variant name, `Some`, `None`, `Ok` and `Err` included.
    /// `ns.Color.Red`: the loader checks `ns` and reduces the path to the variant name.
    fn pattern(&mut self) -> Written {
        let first = self.pat_atom();
        match self.peek() {
            Tok::Pipe => {
                Written::Nested(self.others(first.into_pat(), |b| b.pat_atom().into_pat()))
            }
            _ => first,
        }
    }

    /// `first` with the patterns after it between `|`, each read by `one`.
    fn others(&mut self, first: Pat, one: fn(&mut Self) -> Pat) -> Pat {
        if self.peek() != &Tok::Pipe {
            return first;
        }
        let mut all = vec![first];
        while self.eat(&Tok::Pipe) {
            all.push(one(self));
        }
        Pat::Any(all)
    }

    fn pat_atom(&mut self) -> Written {
        let (line, col) = self.binder_pos();
        let at = Id::started((line, col));
        if self.peek() == &Tok::LParen {
            // A name alone in its parentheses is what it is without them.
            return match self.payloads() {
                Pat::Bind(b) if b.name != "_" => Written::Flat(b.name, Vec::new(), b.id),
                p => Written::Nested(p),
            };
        }
        if let Some(l) = self.literal() {
            return Written::Nested(Pat::Literal(self.values(l), at));
        }
        let mut name = self.ident();
        if name == "_" {
            return Written::Nested(Pat::Bind(Binder {
                name,
                line,
                col,
                id: at,
            }));
        }
        while self.eat(&Tok::Dot) {
            name = format!("{name}.{}", self.ident());
        }
        if self.eat(&Tok::LBrace) {
            let mut fields = Vec::new();
            self.list_to(&Tok::RBrace, |b| fields.push(b.pat_field()));
            return Written::Nested(Pat::Fields(name, fields, at));
        }
        // The payloads up to the first that is no binder, then every one.
        let (mut binds, mut kids) = (Vec::new(), Vec::new());
        if self.eat(&Tok::LParen) {
            self.list_to(&Tok::RParen, |b| {
                let first = b.payload();
                match b.others(first, Self::payload) {
                    Pat::Bind(b) if kids.is_empty() => binds.push(b),
                    p => {
                        kids.extend(binds.drain(..).map(Pat::Bind));
                        kids.push(p);
                    }
                }
            });
        }
        match kids.is_empty() {
            true => Written::Flat(name, binds, at),
            false => Written::Nested(Pat::Variant(name, kids, at)),
        }
    }

    /// A field of a pattern: `at: p`, or `at`, which binds the field's own name.
    fn pat_field(&mut self) -> (String, Pat) {
        let (line, col) = self.binder_pos();
        let field = self.ident();
        let p = match self.eat(&Tok::Colon) {
            true => {
                let first = self.payload();
                self.others(first, Self::payload)
            }
            false => Pat::Bind(Binder {
                name: field.clone(),
                line,
                col,
                id: Id::started((line, col)),
            }),
        };
        (field, p)
    }

    /// A pattern on a payload, where a name alone binds it unless it starts with
    /// a capital, as a variant does. `red()` is a variant too.
    fn payload(&mut self) -> Pat {
        if self.peek() == &Tok::LParen {
            return self.payloads();
        }
        let p = self.pat_atom();
        let called = self.last_token().is_some_and(|t| t.tok == Tok::RParen);
        match p {
            Written::Flat(name, _, id)
                if !called && !name.contains('.') && !name.starts_with(char::is_uppercase) =>
            {
                let (line, col) = id.start();
                Pat::Bind(Binder {
                    name,
                    line,
                    col,
                    id,
                })
            }
            p => p.into_pat(),
        }
    }

    /// `(p, q)`: the pattern of a tuple, or the one pattern in the parentheses.
    fn payloads(&mut self) -> Pat {
        let at = Id::started(self.binder_pos());
        self.at += 1;
        let mut kids = Vec::new();
        self.list_to(&Tok::RParen, |b| {
            let first = b.payload();
            kids.push(b.others(first, Self::payload));
        });
        match kids.len() {
            1 => kids.remove(0),
            _ => Pat::Variant(TUPLE.to_string(), kids, at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    fn parse_src(s: &str) -> Program {
        parse(lex(s).unwrap()).unwrap()
    }

    fn quote_refused(parts: &[&str]) -> bool {
        let parts: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
        skeleton_refusal(&parts, ((1, 1), None), &HashSet::new()).is_some()
    }

    #[test]
    fn only_an_import_its_tests_alone_spell_is_test_only() {
        let src = "import { panic, assertEq } from \"std/assert\"\n\
                   import { assert } from \"std/assert\"\n\
                   import { unused } from \"./x\"\n\
                   fn f() { panic(\"x\") }\n\
                   test \"t\" { assertEq(1, 1)\n assert(true) }\n";
        let only = test_only_imports(&lex(src).unwrap());
        assert_eq!(only, HashSet::from([(2, 1)]));
    }

    #[test]
    fn an_import_only_a_tests_mark_spells_is_the_tests() {
        let src = "import { Retry } from \"std/test\"\nimport { cli } from \"std/cli\"\n\
                   @Retry { times: 2 }\ntest \"a\" {}\n@cli type C = { a: Int64 }\n";
        let only = test_only_imports(&lex(src).unwrap());
        assert_eq!(only, HashSet::from([(1, 1)]));
    }

    #[test]
    fn a_comma_ends_the_parameters_of_a_method_with_no_self() {
        for src in [
            "protocol P { fn make(a: Int64,) -> Self }\n",
            "impl P for T { fn make(a: Int64,) -> T { return t } }\n",
        ] {
            let (_, errors) = parse_accum(lex(src).unwrap());
            assert!(errors.is_empty(), "{src}: {errors:?}");
        }
    }

    #[test]
    fn a_quote_of_each_kind_parses() {
        let quotes: &[&[&str]] = &[
            &[""],
            &[", "],
            &[" else "],
            &["fn f() {}\nlet a = 1"],
            &["let a = 1\nfn f() {}"],
            &["let a = 1\nreturn a"],
            &["a + 1"],
            &["a().push(1)"],
            &["if a { 1 } else { 2 } + 3"],
            &["Array<Int64>"],
            &["{ a: Int64 }"],
            &["fn(Int64) -> Bool"],
            &["port: 1, host: h"],
            &["n: Array<Int64>, m: read T"],
            &["Some(x) => x"],
            &["A => 1, B => { 2 }"],
        ];
        for parts in quotes {
            assert!(!quote_refused(parts), "{parts:?}");
        }
    }

    #[test]
    fn a_hole_stands_where_the_grammar_says() {
        let quotes: &[&[&str]] = &[
            &["", ""],
            &["get", "(r)"],
            &["", "_", ""],
            &["fn ", "() {}"],
            &["", "\nfn f() {}"],
            &["fn f() {}\n", ""],
            &["", "\nreturn 1"],
            &["fn f() {\n    ", "\n}"],
            &["", "\n(a).push(1)"],
            &["", "\n(a, b)"],
            &["", "\n[i] = 1"],
            &["fn f(", ") {}"],
            &["fn f(\n", "\n) {}"],
            &["P { ", " }"],
            &["type T = { ", " }"],
            &["match x { ", " }"],
            &["impl P for T { ", " }"],
            &["protocol P { ", " }"],
            &["contract C { ", " }"],
            &["contract C { fn m(", ") }"],
            &["import { ", " } from \"x\""],
            &["import { a } from ", ""],
            &["import * as a from ", "(1)"],
            &["Array<", ">"],
            &["", ": ", ""],
            &["", " => ", ""],
            &["// ", "\nfn f() {}"],
            &["\"\\{", "}\""],
            &["P { ", " }.x"],
            &["fn f<", ">(x: ", "<Int64>) {}"],
            &["contract C { let ", ": Int64\nfn ", "() }"],
        ];
        for parts in quotes {
            assert!(!quote_refused(parts), "{parts:?}");
        }
    }

    #[test]
    fn a_quote_is_refused_where_no_list_or_name_stands() {
        let quotes: &[&[&str]] = &[
            &[") {} fn g("],
            &["} fn g() {"],
            &["fn ("],
            &["foo()\nfn f() {}"],
            &["fn f() {}\nfoo()"],
            &["export ", ""],
            &["fn f(a: Int64, ", ") {}"],
            &["P { a: 1, ", " }"],
            &["match x { ", ", A => 1 }"],
            &["impl P for T { ", "\nfn m(self) {} }"],
            &["let s = \"a", "b\""],
            &["import { a } from", ""],
            &["from ", " \"x\" fn f() {}"],
        ];
        for parts in quotes {
            assert!(quote_refused(parts), "{parts:?}");
        }
    }

    /// Every `#unit.local` a numbered tree's `{:#?}` prints.
    fn ids(dbg: &str) -> Vec<(u32, u32)> {
        dbg.split('#')
            .skip(1)
            .map(|t| {
                let id: String = t
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                let (unit, local) = id.split_once('.').unwrap();
                (unit.parse().unwrap(), local.parse().unwrap())
            })
            .collect()
    }

    #[test]
    fn parse_numbers_each_unit_once_from_one() {
        let p = parse_src(
            r#"type P = { x: Int64 }
impl Show for P { fn toString(self) -> String { "p" } }
fn main() -> Int64 {
  let mut a = [1, 2]
  a[0] = a[0] + 1
  let f = (y) -> { return y }
  while let Some(x) = a.pop() { print("{x}") }
  return 0
}"#,
        );
        let mut units: std::collections::HashMap<u32, Vec<u32>> = Default::default();
        for (unit, local) in ids(&format!("{p:#?}")) {
            assert!(unit < p.units, "unit {unit} of {}", p.units);
            units.entry(unit).or_default().push(local);
        }
        for locals in units.values_mut() {
            locals.sort();
            assert_eq!(*locals, (1..=locals.len() as u32).collect::<Vec<_>>());
        }
    }

    #[test]
    fn an_edit_in_one_unit_renumbers_no_other() {
        let src = |extra: &str| {
            parse_src(&format!(
                "fn a() -> Int64 {{ return 1 + 2 }}
fn b() -> Int64 {{ {extra}return 3 }}
fn c(x: Int64) -> Int64 {{ return x }}
test \"t\" {{ assert(c(1) == 1) }}"
            ))
        };
        let (before, after) = (src(""), src("let y = [4, 5]\n"));
        let unit = |p: &Program, i: usize| ids(&format!("{:#?}", p.functions[i]));
        assert_ne!(unit(&before, 1), unit(&after, 1));
        assert_eq!(unit(&before, 0), unit(&after, 0));
        assert_eq!(unit(&before, 2), unit(&after, 2));
        let tests = |p: &Program| ids(&format!("{:#?}", p.tests));
        assert_eq!(tests(&before), tests(&after));
    }

    fn first_call(p: &Program) -> String {
        let main = p.functions.iter().find(|f| f.name == "main").unwrap();
        let mut got = None;
        let mut grab = |e: &mut Expr| {
            if let Expr::Call { name, .. } = e {
                got.get_or_insert(name.clone());
            }
        };
        let mut body = main.block().clone();
        crate::project::walk_block(&mut body, &mut grab);
        got.unwrap_or_default()
    }

    /// The method spellings of `crate::prelude::METHODS`.
    fn methods() -> impl Iterator<Item = (&'static str, &'static str)> {
        (crate::prelude::METHODS.iter()).map(|m| (m.name, m.internal()))
    }

    /// A member that a protocol of the module declares takes the name of a builtin
    /// that gives its receiver back, since the tree of `recv.m(..)` depends on it. No
    /// other declaration takes a method-form builtin's name: the receiver's type picks
    /// the callee in the check.
    #[test]
    fn only_a_member_takes_a_rebuilding_builtins_name() {
        for (surface, internal) in methods() {
            let member = match crate::prelude::rebuilds(internal) {
                true => surface,
                false => internal,
            };
            for (item, called) in [
                (
                    format!("fn {surface}(x: Int64) -> Int64 {{ return x }}"),
                    internal,
                ),
                (format!("import {{ {surface} }} from \"lib\""), internal),
                (
                    format!("protocol P {{ fn {surface}(self) -> Int64 }}"),
                    member,
                ),
                (
                    format!("impl T {{ fn {surface}(self) -> Int64 {{ return 1 }} }}"),
                    internal,
                ),
            ] {
                let main = format!("\nfn main() -> Int64 {{ let y = 1\n return y.{surface}() }}");
                let p = parse_src(&(item.clone() + &main));
                assert_eq!(first_call(&p), called, "{item}");
            }
        }
    }

    /// Nothing declares the name, so the builtin keeps it.
    #[test]
    fn a_method_builtin_keeps_its_name_when_nothing_else_claims_it() {
        for (surface, internal) in methods() {
            let p = parse_src(&format!(
                "fn main() -> Int64 {{ let y = 1\n return y.{surface}() }}"
            ));
            assert_eq!(first_call(&p), internal, "`{surface}` with no declaration");
        }
    }

    /// An `impl` method overrides a method-form builtin for its receiver type only;
    /// counting it as a module declaration would take the builtin from every other
    /// receiver (`std/collections/slots`, `examples/container.vyrn`).
    #[test]
    fn an_impl_method_does_not_claim_a_method_builtin_name() {
        let p = parse_src(
            "type Ring = { data: Array<Int64> }\n\
             impl Copy for Ring { fn copy(self) -> Ring { return Ring { data: [] } } }\n\
             fn main() -> Int64 { let s = \"x\"\n let t = s.copy()\n return 0 }",
        );
        let main = p.functions.iter().find(|f| f.name == "main").unwrap();
        let mut names = Vec::new();
        let mut grab = |e: &mut Expr| {
            if let Expr::Call { name, .. } = e {
                names.push(name.clone());
            }
        };
        let mut body = main.block().clone();
        crate::project::walk_block(&mut body, &mut grab);
        assert!(names.contains(&"@copy".to_string()), "got {names:?}");
    }

    // Projections.

    #[test]
    fn place_and_yield_stay_ordinary_identifiers() {
        // The retired spelling's words stay contextual: a program using either as a
        // name keeps working.
        let p = parse_src(
            "fn place(yield: Int64) -> Int64 { let place = yield + 1\n return place }\n\
             fn main() -> Int64 { return place(1) }",
        );
        assert!(p.functions.iter().any(|f| f.name == "place"));
    }

    #[test]
    fn a_projection_carries_its_receiver_capability() {
        let p = parse_src(
            "type Ring = { data: Array<Int64> }\n\
             impl Index for Ring {\n\
                 fn at(read self, i: Int64) -> read Int64 { return self.data[i] }\n\
                 fn atSet(modify self, i: Int64) -> modify Int64 { return self.data[i] }\n\
             }\n\
             fn main() -> Int64 { return 0 }",
        );
        let ps = &p.impls[0].places;
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].params[0].capability, Capability::Read);
        assert_eq!(ps[1].params[0].capability, Capability::Modify);
    }

    #[test]
    fn a_protocol_declares_a_projection() {
        // The result capability marks the requirement, under the receiver rule an
        // impl member follows.
        let p = parse_src(
            "protocol Pick { fn at(read self, i: Int64) -> read Int64 }\n\
             fn main() -> Int64 { return 0 }",
        );
        let sig = &p.protocols[0].methods[0];
        assert_eq!(sig.result_cap, Some(Capability::Read));
        let src = "protocol Pick { fn at(self, i: Int64) -> modify Int64 }\n\
                   fn main() -> Int64 { return 0 }";
        let (_, errs) = parse_accum(lex(src).unwrap());
        assert!(
            errs.iter()
                .any(|e| e.message.contains("receiver must be `modify self`")),
            "{errs:?}"
        );
    }

    // The refutable `let`.

    #[test]
    fn a_refutable_let_desugars_to_a_match_with_a_default_arm() {
        let p = parse_src(
            "type Circle = { value: Int64 } type Dot = {} type Shape = Circle | Dot\n\
             fn main() -> Int64 { let c = Circle(7)\n let Circle(r) = c\n return r }",
        );
        let f = p.functions.iter().find(|f| f.name == "main").unwrap();
        let Stmt::Let { name, value, .. } = &f.block().stmts[1] else {
            panic!("expected the desugared let, got {:?}", f.block().stmts[1]);
        };
        assert_eq!(name, "r");
        let Expr::Match { arms, .. } = value else {
            panic!("expected a match initializer, got {value:?}");
        };
        assert_eq!(arms.len(), 2);
        assert!(
            matches!(&arms[0].pattern, Pattern::Variant(v, b, _) if v == "Circle" && b.len() == 1 && b[0].name == "r")
        );
        assert!(matches!(&arms[1].pattern, Pattern::Other));
        // The trap is an ordinary `panic`: the wording has one source and the loader
        // stamps the site.
        let Some(Expr::Call { name, args, .. }) = arms[1].body.as_expr() else {
            panic!("expected the panic arm");
        };
        assert!(crate::ast::is_panic(name));
        assert!(matches!(&args[0], Expr::Str(s, _) if s == "let `Circle(..)` did not match"));
    }

    #[test]
    fn a_multi_payload_refutable_let_binds_each_position() {
        let p = parse_src(
            "type Two = { first: Int64, second: Int64 } type Zero = {} type Pair = Two | Zero\n\
             fn main() -> Int64 { let q = Two(1, 2)\n let Two(a, b) = q\n return a + b }",
        );
        let f = p.functions.iter().find(|f| f.name == "main").unwrap();
        // One `let` per binder; the positions a statement does not keep get
        // `@`-prefixed binders.
        let lets: Vec<&String> = f.block().stmts[1..3]
            .iter()
            .map(|s| match s {
                Stmt::Let { name, .. } => name,
                other => panic!("expected a let, got {other:?}"),
            })
            .collect();
        assert_eq!(lets, ["a", "b"]);
    }

    #[test]
    fn a_type_named_read_still_parses_in_return_position() {
        // The result capability counts only where a type follows, so `-> read {`
        // keeps `read` as a type name and the brace as the body.
        let p = parse_src(
            "type read = { v: Int64 }\n\
             fn f() -> read { return read { v: 1 } }\n\
             fn main() -> Int64 { return 0 }",
        );
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        assert_eq!(f.ret, Type::Named("read".into()));
    }

    fn if_let(s: &Stmt) -> (&Pattern, &Expr, &Block, &Block) {
        let Stmt::Expr(m, _) = s else {
            panic!("expected a statement match, found {s:?}");
        };
        m.as_if_let().expect("an if-let match")
    }

    #[test]
    fn if_let_parses_to_a_match_with_a_default_arm() {
        let src = "fn main() -> Int64 {                    if let Some(v) = f() { return v } else { return 0 } }";
        let p = parse_src(src);
        let (pat, _, _, els) = if_let(&p.functions[0].block().stmts[0]);
        assert!(matches!(pat, Pattern::Variant(v, ..) if v == "Some"));
        assert!(matches!(els.stmts[0], Stmt::Return { .. }));
    }

    #[test]
    fn while_let_desugars_to_while_true_with_if_let_else_break() {
        let src = "fn main() -> Int64 { while let Some(v) = f() { print(v) } return 0 }";
        let p = parse_src(src);
        let Stmt::While { cond, body, .. } = &p.functions[0].block().stmts[0] else {
            panic!("expected a while loop");
        };
        assert_eq!(*cond, Expr::Bool(true, Id::NEW));
        let (_, _, _, els) = if_let(&body.stmts[0]);
        assert!(matches!(els.stmts[0], Stmt::Break { .. }));
    }

    #[test]
    fn else_if_let_chains() {
        let src = "fn main() -> Int64 {                    if let Some(a) = f() { return a }                    else if let Ok(b) = g() { return b }                    else { return 0 } }";
        let p = parse_src(src);
        let (_, _, _, els) = if_let(&p.functions[0].block().stmts[0]);
        if_let(&els.stmts[0]);
    }

    #[test]
    fn semicolons_are_optional() {
        // No terminators: statements end where an expression cannot extend.
        let src = "fn main() -> Int64 {\n\
                   let a = 1\n\
                   let mut b = 2\n\
                   b = b + a\n\
                   return b\n\
                   }";
        let p = parse_src(src);
        let f = &p.functions[0];
        assert_eq!(f.block().stmts.len(), 4);
        assert!(matches!(f.block().stmts[0], Stmt::Let { .. }));
        assert!(matches!(f.block().stmts[2], Stmt::Assign { .. }));
        assert!(matches!(
            f.block().stmts[3],
            Stmt::Return { value: Some(_), .. }
        ));
    }

    #[test]
    fn else_if_desugars_to_nested_if_with_honest_lines() {
        // `else if` nests: the else-block holds one statement, the chained `if`, with
        // its own line.
        let src = "fn f() -> Int64 {\n\
                   if a == 1 {\n\
                   return 1\n\
                   } else if a == 2 {\n\
                   return 2\n\
                   } else {\n\
                   return 3\n\
                   }\n\
                   }";
        let p = parse_src(src);
        let f = &p.functions[0];
        let Stmt::If {
            else_block: Some(eb),
            ..
        } = &f.block().stmts[0]
        else {
            panic!("expected an if with an else");
        };
        // The else-block holds the chained `if`, at source line 4.
        assert_eq!(eb.stmts.len(), 1);
        let Stmt::If {
            line,
            else_block: Some(inner),
            ..
        } = &eb.stmts[0]
        else {
            panic!("else-block's sole statement is the chained if");
        };
        assert_eq!(*line, 4, "chained if keeps its own line for diagnostics");
        assert_eq!(inner.stmts.len(), 1);
        assert!(matches!(inner.stmts[0], Stmt::Return { .. }));
    }

    #[test]
    fn else_if_equals_the_nested_form() {
        // `else if` and a hand-written `else { if }` give identical trees.
        let sugar = parse_src(
            "fn f() -> Int64 { if a { return 1 } else if b { return 2 } else { return 3 } }",
        );
        let nested = parse_src(
            "fn f() -> Int64 { if a { return 1 } else { if b { return 2 } else { return 3 } } }",
        );
        assert_eq!(sugar.functions[0].body, nested.functions[0].body);
    }

    const B1: &str = "theorem oddSumSquare(n: Nat) where oddSum(n) == n * n {\n    induction n {\n        Zero => simp(oddSum),\n        Succ(k), ih => simp(oddSum, ih) ring,\n    }\n}\n";

    #[test]
    fn a_theorem_parses_to_its_tactics() {
        let p = parse_src(B1);
        let t = &p.theorems[0];
        assert_eq!(t.name, "oddSumSquare");
        let [TacticAt {
            tactic: Tactic::Induction(on, arms),
            ..
        }] = &t.tactics[..]
        else {
            panic!("one induction, found {:?}", t.tactics);
        };
        assert_eq!(on, "n");
        assert_eq!((arms[0].ctor.as_str(), arms[0].names.len()), ("Zero", 0));
        assert_eq!(arms[1].names, ["k", "ih"]);
        let tactics: Vec<&Tactic> = arms[1].tactics.iter().map(|s| &s.tactic).collect();
        assert!(matches!(&tactics[..], [Tactic::Simp(es), Tactic::Ring] if es.len() == 2));
    }

    #[test]
    fn a_tactic_spans_its_word_to_its_last_token() {
        let p = parse_src(B1);
        let induction = &p.theorems[0].tactics[0];
        let at = |line, col| crate::gen::Pos { line, col };
        assert_eq!((induction.from, induction.to), (at(2, 5), at(5, 6)));
        let Tactic::Induction(_, arms) = &induction.tactic else {
            panic!("an induction");
        };
        let simp = &arms[1].tactics[0];
        assert_eq!((arms[1].from, arms[1].to), (at(4, 9), at(4, 45)));
        assert_eq!((simp.from, simp.to), (at(4, 24), at(4, 40)));
    }

    #[test]
    fn a_word_that_is_no_tactic_is_refused() {
        let src = "theorem t(n: Nat) where n == n { blast }";
        let e = parse(lex(src).unwrap()).unwrap_err();
        assert!(e.message.contains("expected a tactic"), "{}", e.message);
    }

    #[test]
    fn namespace_import_parses() {
        // `import * as ns from <source>` binds a namespace and no flat names.
        let p = parse_src(
            "import * as api from \"./api\" \
             import * as ui from pages(\"./pages\") \
             fn main() -> Int64 { return 0 }",
        );
        assert_eq!(p.imports[0].namespace.as_deref(), Some("api"));
        assert!(p.imports[0].names.is_empty());
        assert!(matches!(&p.imports[0].source, ImportSource::Path(s) if s == "./api"));
        assert_eq!(p.imports[1].namespace.as_deref(), Some("ui"));
        assert!(
            matches!(&p.imports[1].source, ImportSource::Generator { name, .. } if name == "pages")
        );
    }

    #[test]
    fn namespace_qualified_type_and_record_parse() {
        // `ns.User` in a type position and `ns.Req { .. }` record construction.
        let p = parse_src(
            "import * as api from \"./api\" \
             fn main() -> Int64 { let r: api.User = api.Req { id: 1 } return 0 }",
        );
        let Stmt::Let {
            ty: Some(ty),
            value,
            ..
        } = &p.functions[0].block().stmts[0]
        else {
            panic!("let with type")
        };
        assert_eq!(*ty, Type::Named("api.User".into()));
        assert!(matches!(value, Expr::StructLit { name, .. } if name == "api.Req"));
    }

    #[test]
    fn gen_fn_parses_as_a_generator_marked_function() {
        // `gen fn` is an ordinary function with `is_gen` set.
        let p = parse_src(
            "gen fn make(dir: String) -> String { return \"fn x() -> Int64 { return 0 }\" } \
             fn main() -> Int64 { return 0 }",
        );
        let g = p.functions.iter().find(|f| f.name == "make").unwrap();
        assert!(g.is_gen);
        assert!(!g.is_extern);
        let m = p.functions.iter().find(|f| f.name == "main").unwrap();
        assert!(!m.is_gen);
    }

    #[test]
    fn export_to_names_its_paths_and_leaves_to_a_name_elsewhere() {
        let p = parse_src(
            "export to \"./a\", \"std/b\" gen fn g() -> String { return \"\" } \
             export type to = Int64 \
             fn main() -> Int64 { let to = 1 return to }",
        );
        let g = p.functions.iter().find(|f| f.name == "g").unwrap();
        assert!(g.is_gen && g.exported);
        assert_eq!(*g.export_to, ["./a", "std/b"]);
        assert!(p
            .type_decls
            .iter()
            .any(|t| t.name == "to" && t.export_to.is_empty()));
    }

    /// `export module to` narrows each export that names no importers, and is a name elsewhere.
    #[test]
    fn module_to_narrows_the_exports_of_the_file() {
        let p = parse_src(
            "/// What the module is.\n\nexport module to \"./a\", \"std/b\"\n\
             export fn f(module: Int64) -> Int64 { return module }\n\
             export to \"./c\" type T = Int64\n\
             fn own() {}",
        );
        assert_eq!(*p.module_to, ["./a", "std/b"]);
        assert_eq!(*p.functions[0].export_to, ["./a", "std/b"]);
        assert_eq!(*p.type_decls[0].export_to, ["./c"]);
        assert!(p.functions[1].export_to.is_empty());
    }

    #[test]
    fn export_gen_fn_parses() {
        let p = parse_src(
            "export gen fn g() -> String { return \"\" } fn main() -> Int64 { return 0 }",
        );
        let g = p.functions.iter().find(|f| f.name == "g").unwrap();
        assert!(g.is_gen && g.exported);
    }

    #[test]
    fn mut_fn_parses_and_export_goes_outside() {
        // `mut fn` declares that a procedure changes state; `export` is outermost.
        let p = parse_src(
            "export mut fn create(x: Int64) -> Int64 { return x } \
             mut fn touch() {} \
             fn read() -> Int64 { return 0 } \
             fn main() -> Int64 { let mut n = 0 return n }",
        );
        let c = p.functions.iter().find(|f| f.name == "create").unwrap();
        assert!(c.is_mut && c.exported && !c.is_gen && !c.is_extern);
        assert!(
            p.functions
                .iter()
                .find(|f| f.name == "touch")
                .unwrap()
                .is_mut
        );
        assert!(
            !p.functions
                .iter()
                .find(|f| f.name == "read")
                .unwrap()
                .is_mut
        );
        // A local `let mut` is untouched: `mut` starts a declaration only before `fn`
        // at the top level.
        assert!(
            matches!(&p.functions.iter().find(|f| f.name == "main").unwrap().block().stmts[0],
            Stmt::Let { name, mutable: true, .. } if name == "n")
        );
    }

    #[test]
    fn gen_is_still_an_identifier_elsewhere() {
        // `gen` as a variable name is unharmed.
        let p = parse_src("fn main() -> Int64 { let gen = 3 return gen }");
        let f = &p.functions[0];
        assert!(matches!(&f.block().stmts[0], Stmt::Let { name, .. } if name == "gen"));
    }

    #[test]
    fn import_from_generator_call_parses() {
        // `import { .. } from ident(args)`.
        let p = parse_src(
            "import { t, TransKey } from i18n(\"./locales\", 3) \
             fn main() -> Int64 { return 0 }",
        );
        let imp = &p.imports[0];
        let names: Vec<(&str, usize)> = (imp.names.iter())
            .map(|n| (n.original.as_str(), n.col))
            .collect();
        assert_eq!(names, [("t", 10), ("TransKey", 13)]);
        match &imp.source {
            ImportSource::Generator { name, args, .. } => {
                assert_eq!(name, "i18n");
                assert_eq!(args.len(), 2);
                assert!(matches!(&args[0], Expr::Str(s, _) if s == "./locales"));
                assert!(matches!(&args[1], Expr::Int(3, _)));
            }
            other => panic!("expected a generator source, got {other:?}"),
        }
    }

    #[test]
    fn import_aliasing_parses_original_and_alias() {
        // `original as alias`; a bare name keeps `alias: None`.
        let p = parse_src(
            "import { getUser as fetchUser, User } from \"./api\" \
             fn main() -> Int64 { return 0 }",
        );
        assert_eq!(
            p.imports[0].names,
            vec![
                ImportName {
                    original: "getUser".into(),
                    alias: Some("fetchUser".into()),
                    col: 10,
                },
                ImportName {
                    col: 32,
                    ..ImportName::bare("User")
                },
            ]
        );
        assert_eq!(p.imports[0].names[0].local(), "fetchUser");
        assert_eq!(p.imports[0].names[1].local(), "User");
    }

    #[test]
    fn as_is_still_an_identifier_elsewhere() {
        // A variable named `as` is unharmed.
        let p = parse_src("fn main() -> Int64 { let as = 3 return as }");
        let f = &p.functions[0];
        assert!(matches!(&f.block().stmts[0], Stmt::Let { name, .. } if name == "as"));
    }

    #[test]
    fn inline_field_where_desugars_to_synthetic_validated_type() {
        let src = "type User = { name: String where value.byteLength >= 3, age: Int64 } \
                   fn main() -> Int64 { return 0 }";
        let p = parse_src(src);
        // The synthetic `User.name` declaration carries the predicate,
        let synth = p
            .type_decls
            .iter()
            .find(|t| t.name == "User.name")
            .expect("synthetic decl");
        assert_eq!(synth.base, Type::string());
        assert!(synth.predicate.is_some());
        // and the field's type names it.
        let user = p.type_decls.iter().find(|t| t.name == "User").unwrap();
        let Type::Record(fields) = &user.base else {
            panic!("record")
        };
        assert_eq!(fields[0].ty, Type::Named("User.name".into()));
        assert_eq!(fields[1].ty, Type::Int, "unrefined fields untouched");
        assert!(user.predicate.is_none());
    }

    #[test]
    fn inline_field_where_composes_with_cross_field_where() {
        let src = "type R = { a: Int64 where value > 0, b: Int64 } where a < b \
                   fn main() -> Int64 { return 0 }";
        let p = parse_src(src);
        let r = p.type_decls.iter().find(|t| t.name == "R").unwrap();
        assert!(
            r.predicate.is_some(),
            "cross-field where stays on the record"
        );
        assert!(
            p.type_decls.iter().any(|t| t.name == "R.a"),
            "field where desugars"
        );
    }

    #[test]
    fn parses_top_level_let_module_state() {
        // `let [mut] name [: Type] = init` at the top level.
        let src = "let mut hits: Int64 = 0\n\
                   let banner = \"hi\"\n\
                   fn main() -> Int64 { return 0 }";
        let p = parse_src(src);
        assert_eq!(p.globals.len(), 2);
        assert_eq!(p.globals[0].name, "hits");
        assert!(p.globals[0].mutable);
        assert_eq!(p.globals[0].ty, Some(Type::Int));
        assert_eq!(p.globals[1].name, "banner");
        assert!(!p.globals[1].mutable);
        assert_eq!(p.globals[1].ty, None);
    }

    #[test]
    fn top_level_let_doc_comment_attaches() {
        let src = "/// the live counter\nlet mut hits = 0\nfn main() -> Int64 { return 0 }";
        let p = parse_src(src);
        assert_eq!(p.globals[0].doc.as_deref(), Some("the live counter"));
    }

    #[test]
    fn bad_top_level_let_recovers_to_next_decl() {
        // A malformed global must not swallow the next function: recovery skips to
        // the next top-level `fn`.
        let src = "let 123 = 5\nfn main() -> Int64 { return 0 }";
        let (p, errors) = parse_accum(lex(src).unwrap());
        assert!(
            !errors.is_empty(),
            "expected a parse error for the bad global"
        );
        assert!(
            p.functions.iter().any(|f| f.name == "main"),
            "recovered to `main`"
        );
    }

    // Test blocks.

    #[test]
    fn parses_test_declaration() {
        let src = "test \"adds\" {\n\
                   assert(1 + 1 == 2)\n\
                   assertEq(2 + 2, 4)\n\
                   }";
        let p = parse_src(src);
        assert_eq!(p.tests.len(), 1);
        assert_eq!(p.tests[0].name, "adds");
        assert_eq!(p.tests[0].body.stmts.len(), 2);
        assert_eq!(p.tests[0].line, 1);
    }

    #[test]
    fn test_is_only_contextual_before_a_string() {
        // `test` not followed by a string is a plain variable.
        let src = "fn main() -> Int64 { let test = 5 return test }";
        let p = parse_src(src);
        assert!(p.tests.is_empty());
        assert_eq!(p.functions[0].block().stmts.len(), 2);
    }

    #[test]
    fn test_doc_comment_attaches() {
        let src = "/// checks the happy path\ntest \"ok\" { assert(true) }";
        let p = parse_src(src);
        assert_eq!(p.tests[0].doc.as_deref(), Some("checks the happy path"));
    }

    #[test]
    fn bad_test_recovers_to_next_decl() {
        // A malformed test body must not swallow the next function.
        let src = "test \"broken\" { let = }\nfn main() -> Int64 { return 0 }";
        let (p, errors) = parse_accum(lex(src).unwrap());
        assert!(
            !errors.is_empty(),
            "expected a parse error for the bad test"
        );
        assert!(
            p.functions.iter().any(|f| f.name == "main"),
            "recovered to `main`"
        );
    }

    // Bench blocks.

    #[test]
    fn parses_bench_declaration() {
        let src = "bench \"push\" {\n\
                   let mut xs: Array<Int64> = []\n\
                   blackBox(xs.length)\n\
                   }";
        let p = parse_src(src);
        assert_eq!(p.benches.len(), 1);
        assert_eq!(p.benches[0].name, "push");
        assert_eq!(p.benches[0].body.stmts.len(), 2);
        assert_eq!(p.benches[0].line, 1);
        assert!(p.tests.is_empty());
    }

    #[test]
    fn bench_is_only_contextual_before_a_string() {
        // `bench` not followed by a string is a plain variable.
        let src = "fn main() -> Int64 { let bench = 5 return bench }";
        let p = parse_src(src);
        assert!(p.benches.is_empty());
        assert_eq!(p.functions[0].block().stmts.len(), 2);
    }

    #[test]
    fn bench_doc_comment_attaches() {
        let src = "/// times the hot path\nbench \"hot\" { blackBox(1) }";
        let p = parse_src(src);
        assert_eq!(p.benches[0].doc.as_deref(), Some("times the hot path"));
    }

    #[test]
    fn stray_semicolon_after_block_statement_is_tolerated() {
        // A stray `;` after `if { .. }` is skipped.
        let src = "fn main() -> Int64 { if true { print(1) }; return 0 }";
        let p = parse_src(src);
        assert_eq!(p.functions[0].block().stmts.len(), 2);
    }

    #[test]
    fn gteq_splits_when_closing_a_generic() {
        // The lexer max-munches `>=`; the parser splits it.
        let src = "fn main() -> Int64 { let x: Array<Int64>= [] return x.length }";
        let p = parse_src(src);
        assert!(matches!(
            p.functions[0].block().stmts[0],
            Stmt::Let {
                ty: Some(Type::App(Head::Intrinsic(Intrinsic::Array), _)),
                ..
            }
        ));
    }

    #[test]
    fn identifier_before_next_lines_string_is_not_a_tagged_template() {
        // Without semicolons, a statement ending in a variable followed by one
        // starting with a string is not a tagged template: adjacency needs one line.
        let src = "fn main() -> Int64 {\n\
                   let y = 1\n\
                   let z = y\n\
                   print(\"done\")\n\
                   return 0\n\
                   }";
        let p = parse_src(src);
        assert_eq!(p.functions[0].block().stmts.len(), 4);
    }

    #[test]
    fn a_node_in_a_hole_names_the_line_and_column_it_sits_on() {
        // Two lambdas in two holes get two keys (#471).
        let mut p = parse_src("fn main() -> Int64 {\n  print(\"\\{f(x -> x)} \\{f(x -> x)}\")\n}");
        let mut at = Vec::new();
        crate::project::walk_block(
            p.functions[0].body.written_mut().expect("parsed"),
            &mut |e| {
                if let Expr::Lambda { line, col, .. } = e {
                    at.push((*line, *col));
                }
            },
        );
        assert_eq!(at, [(2, 14), (2, 27)]);
    }

    #[test]
    fn failed_generic_decl_does_not_leak_type_params() {
        // After a broken `fn bad<T>`, `T` in the next declaration is a named type,
        // not a stale `Type::Param`.
        let src = "fn bad<T>(x: T -> T { return x } \
                   type T = Int64 \
                   fn ok(x: T) -> T { return x } \
                   fn main() -> Int64 { return ok(1) }";
        let toks = lex(src).unwrap();
        let (prog, errors) = parse_bare(toks);
        assert!(!errors.is_empty(), "the broken decl must actually fail");
        let ok = prog
            .functions
            .iter()
            .find(|f| f.name == "ok")
            .expect("ok parsed");
        assert_eq!(
            ok.params[0].ty,
            Type::Named("T".into()),
            "not a stale Param"
        );
    }

    #[test]
    fn bare_return_before_brace_needs_no_semicolon() {
        let src = "fn f(x: Int64) { if x > 0 { return } print(x) } fn main() -> Int64 { return 0 }";
        let p = parse_src(src);
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        match &f.block().stmts[0] {
            Stmt::If { then_block, .. } => {
                assert!(matches!(
                    then_block.stmts[0],
                    Stmt::Return { value: None, .. }
                ));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn attaches_doc_comments_to_declarations() {
        let src = "/// first line\n/// second line\nfn f() -> Int64 { return 0; }\n\
                   // not a doc\n/// a type doc\ntype T = Int64;\n\
                   //// four slashes: plain comment\nfn main() -> Int64 { return 0; }";
        let p = parse_src(src);
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        assert_eq!(f.doc.as_deref(), Some("first line\nsecond line"));
        let t = p.type_decls.iter().find(|t| t.name == "T").unwrap();
        assert_eq!(t.doc.as_deref(), Some("a type doc"));
        // `//` and `////` are plain comments, so `main` has no doc.
        let m = p.functions.iter().find(|f| f.name == "main").unwrap();
        assert_eq!(m.doc, None);
    }

    /// A `///` block separated from the declaration by a blank line is a file
    /// header, not the declaration's doc (LSP hover and `schemaOf(T).doc` show it).
    #[test]
    fn detached_doc_blocks_do_not_attach() {
        let p = parse_src("/// This file does things.\n/// Extensively.\n\nfn f() -> Int64 { return 0; }\nfn main() -> Int64 { return 0; }");
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        assert_eq!(f.doc, None, "a detached header is not the decl's doc");

        // Only the block directly above the declaration attaches.
        let p = parse_src("/// Header.\n\n/// The real doc.\nfn f() -> Int64 { return 0; }\nfn main() -> Int64 { return 0; }");
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        assert_eq!(f.doc.as_deref(), Some("The real doc."));
    }

    /// A `///` above a method in a `protocol` body attaches to that method; the
    /// blank-line rule applies here too.
    #[test]
    fn attaches_doc_comments_to_protocol_methods() {
        let p = parse_src(
            "protocol P {\n/// what show does\nfn show(self) -> String;\n\
             /// detached\n\nfn debug(self) -> String;\nfn plain(self) -> String;\n}\n\
             fn main() -> Int64 { return 0; }",
        );
        let proto = p.protocols.iter().find(|p| p.name == "P").unwrap();
        let doc = |n: &str| {
            proto
                .methods
                .iter()
                .find(|m| m.name == n)
                .unwrap()
                .doc
                .clone()
        };
        assert_eq!(doc("show").as_deref(), Some("what show does"));
        assert_eq!(doc("debug"), None, "a blank line detaches the block");
        assert_eq!(doc("plain"), None);
    }

    #[test]
    fn parses_precedence() {
        // 1 + 2 * 3 is Add(1, Mul(2, 3)).
        let p = parse_src("fn main() -> Int64 { return 1 + 2 * 3; }");
        let f = &p.functions[0];
        match &f.block().stmts[0] {
            Stmt::Return {
                value:
                    Some(Expr::Binary {
                        op: BinOp::Add,
                        rhs,
                        ..
                    }),
                ..
            } => {
                assert!(matches!(**rhs, Expr::Binary { op: BinOp::Mul, .. }));
            }
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn bitwise_precedence_and_shift_generic_disambiguation() {
        // `x & mask == 0` is `(x & mask) == 0`: bitwise binds tighter than comparison.
        let p = parse_src("fn main() -> Int64 { let b = x & mask == 0; return 0; }");
        let f = &p.functions[0];
        match &f.block().stmts[0] {
            Stmt::Let {
                value: Expr::Binary {
                    op: BinOp::Eq, lhs, ..
                },
                ..
            } => {
                assert!(
                    matches!(
                        **lhs,
                        Expr::Binary {
                            op: BinOp::BitAnd,
                            ..
                        }
                    ),
                    "`x & mask == 0` must be `(x & mask) == 0`, got {lhs:?}"
                );
            }
            other => panic!("unexpected: {other:?}"),
        }

        // `a + b << c` is `(a + b) << c`.
        let p = parse_src("fn main() -> Int64 { let s = a + b << c; return 0; }");
        match &p.functions[0].block().stmts[0] {
            Stmt::Let {
                value:
                    Expr::Binary {
                        op: BinOp::Shl,
                        lhs,
                        ..
                    },
                ..
            } => {
                assert!(matches!(**lhs, Expr::Binary { op: BinOp::Add, .. }));
            }
            other => panic!("unexpected: {other:?}"),
        }

        // A two-generic type and a `>>` shift in one program both parse.
        let p = parse_src(
            "fn f(m: Array<Array<Int64>>) -> Int64 { return m.length >> 1; }\n\
             fn main() -> Int64 { return 0; }",
        );
        let f = p.functions.iter().find(|f| f.name == "f").unwrap();
        assert!(
            matches!(
                f.params[0].ty,
                Type::App(Head::Intrinsic(Intrinsic::Array), _)
            ),
            "nested generic must parse as Array"
        );
        assert!(matches!(
            f.block().stmts[0],
            Stmt::Return {
                value: Some(Expr::Binary { op: BinOp::Shr, .. }),
                ..
            }
        ));
    }

    #[test]
    fn parses_function_with_params() {
        let p = parse_src("fn add(a: Int64, b: Int64) -> Int64 { return a + b; }");
        let f = &p.functions[0];
        assert_eq!(f.name, "add");
        assert_eq!(f.params.len(), 2);
        assert_eq!(f.ret, Type::Int);
    }

    #[test]
    fn parses_region_block() {
        let p = parse_src("fn main() -> Int64 { region { print(1); } return 0; }");
        let f = &p.functions[0];
        match &f.block().stmts[0] {
            Stmt::Region { body, .. } => assert_eq!(body.stmts.len(), 1),
            other => panic!("expected region, got {other:?}"),
        }
    }

    // Statement recovery inside a body.

    #[test]
    fn two_bad_statements_each_report_and_good_ones_survive() {
        let src = "fn main() -> Int64 {\n\
                   let a = ;\n\
                   let good = 1\n\
                   let b = ;\n\
                   return good\n\
                   }";
        let (p, errors) = parse_accum(lex(src).unwrap());
        assert_eq!(
            errors.len(),
            2,
            "one diagnostic per bad statement: {errors:?}"
        );
        assert_eq!(errors[0].line, 2);
        assert_eq!(errors[1].line, 4);
        // The good statements around the bad ones are kept.
        let body = &p.functions[0].block().stmts;
        assert!(body
            .iter()
            .any(|s| matches!(s, Stmt::Let { name, .. } if name == "good")));
        assert!(matches!(body.last(), Some(Stmt::Return { .. })));
    }

    #[test]
    fn a_refused_statement_reports_once_and_stays_in_its_block() {
        // The refusal stands past a `{`, inside `( .. ; .. )`, and past a record's `{`.
        for bad in [
            "{ go() }",
            "go(& x; y & z;)",
            "go(P { x: ; })",
            "go(P { x: ;\n})",
        ] {
            let src = format!(
                "fn main() -> Int64 {{\n\
                 on(() -> {{\n{bad}\n}})\n\
                 return 0\n\
                 }}\n\
                 fn next() {{}}"
            );
            let (p, errors) = parse_accum(lex(&src).unwrap());
            assert_eq!(errors.len(), 1, "{bad}: {errors:?}");
            assert_eq!(errors[0].line, 3, "{bad}");
            assert_eq!(p.functions.len(), 2, "{bad}");
        }
    }

    #[test]
    fn body_error_does_not_hide_a_later_bad_declaration() {
        // A body error must not swallow a separate broken declaration after it, and
        // `main` still parses.
        let src = "fn main() -> Int64 {\n\
                   let x = ;\n\
                   return 0\n\
                   }\n\
                   fn bad<T>(x: T -> T { return x }";
        let (p, errors) = parse_accum(lex(src).unwrap());
        assert!(
            errors.len() >= 2,
            "body error AND decl error both reported: {errors:?}"
        );
        assert_eq!(errors[0].line, 2, "body error comes first in source order");
        assert!(
            errors.iter().any(|e| e.line >= 5),
            "the bad decl is also reported: {errors:?}"
        );
        assert!(
            p.functions.iter().any(|f| f.name == "main"),
            "main survives"
        );
    }

    #[test]
    fn recovery_inside_a_nested_block() {
        // A bad statement in an `if` body recovers within that block.
        let src = "fn main() -> Int64 {\n\
                   let mut n = 0\n\
                   if n == 0 {\n\
                   let x = ;\n\
                   n = 1\n\
                   }\n\
                   return n\n\
                   }";
        let (p, errors) = parse_accum(lex(src).unwrap());
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].line, 4);
        let body = &p.functions[0].block().stmts;
        assert!(
            matches!(body.last(), Some(Stmt::Return { .. })),
            "return survives"
        );
        match body.iter().find(|s| matches!(s, Stmt::If { .. })) {
            Some(Stmt::If { then_block, .. }) => {
                // The bad `let x` is dropped; `n = 1` remains.
                assert!(then_block
                    .stmts
                    .iter()
                    .any(|s| matches!(s, Stmt::Assign { .. })));
            }
            _ => panic!("the `if` statement survives"),
        }
    }

    // A store is one statement: its root, the steps to the place, and the leaf.

    fn store(src: &str) -> (String, Vec<String>, String) {
        let body = parse_src(&format!("fn main() -> Int64 {{ {src} return 0 }}")).functions[0]
            .block()
            .stmts
            .clone();
        let [Stmt::Store {
            name, base, leaf, ..
        }, _] = &body[..]
        else {
            panic!("expected one store and the return, got {body:?}");
        };
        let step = |s: &Step| match s {
            Step::Field(f, _) => format!(".{f}"),
            Step::Index(_) => "[]".to_string(),
        };
        (name.clone(), base.iter().map(step).collect(), step(leaf))
    }

    /// A nested store carries its path whole, root first, with each operand once:
    /// no temp, no move-out, no put-back.
    #[test]
    fn a_nested_store_is_one_statement_with_its_path() {
        assert_eq!(
            store("a[0].f = 9"),
            ("a".into(), vec!["[]".into()], ".f".into())
        );
        assert_eq!(
            store("s.xs[0] = 9"),
            ("s".into(), vec![".xs".into()], "[]".into())
        );
        assert_eq!(
            store("o.i.xs[0] = 9"),
            ("o".into(), vec![".i".into(), ".xs".into()], "[]".into())
        );
        let (_, base, leaf) = store("rows[f()][0] = g()");
        assert_eq!((base.len(), leaf.as_str()), (1, "[]"));
        let dump = format!(
            "{:?}",
            parse_src("fn main() -> Int64 { rows[f()][0] = g()  return 0 }").functions[0].body
        );
        assert_eq!(dump.matches(r#"Call { name: "f""#).count(), 1, "{dump}");
    }

    /// `store_target` reads `@at` and `@slot` as an element step, and answers no
    /// target for a bare name or a call result.
    #[test]
    fn store_target_walks_a_place_from_its_root() {
        let place = |src: &str| match &parse_src(&format!("fn main() -> Int64 {{ let _ = {src} }}"))
            .functions[0]
            .block()
            .stmts[0]
        {
            Stmt::Let { value, .. } => store_target(value),
            other => panic!("{other:?}"),
        };
        let (_, name, base, leaf) = place("a.b[i].c").unwrap();
        assert_eq!((name.as_str(), base.len()), ("a", 2));
        assert!(matches!(leaf, Step::Field(f, _) if f == "c"));
        assert!(place("a").is_none(), "a name is no store target");
        assert!(place("f()[0]").is_none(), "a call result has no address");
    }

    /// `t op= x` builds the tree of `t = t op x`, with each call in the place's
    /// indexes bound once before it.
    #[test]
    fn a_compound_assignment_is_the_assignment_it_abbreviates() {
        let body = |src: &str| {
            let p = parse_src(&format!("fn main() -> Int64 {{ {src} return 0 }}"));
            format!("{:?}", p.functions[0].block().stmts)
        };
        for op in ["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>"] {
            for place in ["n", "p.x", "xs[i]", "p.xs[2].y"] {
                let short = body(&format!("{place} {op}= a - 1"));
                let long = body(&format!("{place} = {place} {op} (a - 1)"));
                assert_eq!(short, long, "{place} {op}=");
            }
        }
        let once = body("rows[f()][i + 1].x += g()");
        for (name, times) in [("f", 1), ("g", 1), ("@pat1_0", 3), ("@pat1_1", 3)] {
            let found = once.matches(&format!("{name:?}")).count();
            assert_eq!(found, times, "{name}: {once}");
        }
        assert!(once.find("\"f\"") < once.find("\"g\""), "{once}");
    }

    /// `>>=` gives a type its two `>` and leaves the `=`.
    #[test]
    fn a_nested_generic_may_touch_the_equals() {
        let body = |src: &str| parse_src(src).functions[0].block().stmts.clone();
        assert_eq!(
            body("fn f() { let x: Array<Array<Int64>>=[] }"),
            body("fn f() { let x: Array<Array<Int64>> = [] }"),
        );
    }

    /// A target no store reaches is refused by its shape, before the value parses.
    #[test]
    fn a_store_target_with_no_place_is_refused_by_shape() {
        let refused = |target: &str| {
            let src = format!("fn main() -> Int64 {{ {target} = 1  return 0 }}");
            let err = parse(crate::lexer::lex(&src).unwrap()).unwrap_err();
            err.message
        };
        assert_eq!(
            refused("f()[0]"),
            crate::rules::Rule::IndexAssignTarget {}.render()
        );
        assert_eq!(
            refused("f()[0].x"),
            crate::rules::Rule::FieldAssignTarget {}.render()
        );
    }

    #[test]
    fn a_removal_over_a_place_stays_a_call_over_it() {
        // The parser hoists nothing, in any position.
        for src in [
            "fn main() -> Int64 { let mut s: S = S { xs: [1] }  if s.xs.pop() == None { return 1 }  return 0 }",
            "fn main() -> Int64 { let mut s: S = S { xs: [1] }  let x = s.xs.pop()  return 0 }",
        ] {
            let p = parse_src(src);
            assert!(format!("{:?}", p.functions[0].block().stmts)
                .contains(r#"Call { name: "@pop", args: [Field"#));
        }
    }

    // A statement `push` writes back through its receiver place.

    #[test]
    fn push_on_variable_desugars_to_assign() {
        // `sq.push(x)` becomes `sq = @push(sq, x)`.
        let p =
            parse_src("fn main() -> Int64 { let mut sq: Array<Int64> = []  sq.push(1)  return 0 }");
        let stmts = &p.functions[0].block().stmts;
        match &stmts[1] {
            Stmt::Assign {
                name,
                value: Expr::Call { name: c, .. },
                ..
            } => {
                assert_eq!(name, "sq");
                assert_eq!(c, "@push");
            }
            other => panic!("expected `sq = @push(sq, 1)`, got {other:?}"),
        }
    }

    #[test]
    fn push_on_record_field_desugars_to_a_field_store() {
        // `r.xs.push(x)` becomes `r.xs = @push(r.xs, x)`.
        let p =
            parse_src("fn main() -> Int64 { let mut r: R = R { xs: [] }  r.xs.push(1)  return 0 }");
        let stmts = &p.functions[0].block().stmts;
        match &stmts[1] {
            Stmt::Store {
                name,
                leaf: Step::Field(field, _),
                value: Expr::Call { name: c, .. },
                ..
            } => {
                assert_eq!(name, "r", "writes back through the record binding");
                assert_eq!(field, "xs");
                assert_eq!(c, "@push");
            }
            other => panic!("expected `r.xs = @push(r.xs, 1)`, got {other:?}"),
        }
    }

    #[test]
    fn push_on_array_element_desugars_to_an_element_store() {
        // `a[i].push(x)` becomes `a[i] = @push(a[i], x)`.
        let p = parse_src(
            "fn main() -> Int64 { let mut a: Array<Int64> = []  a[0].push(1)  return 0 }",
        );
        let stmts = &p.functions[0].block().stmts;
        match &stmts[1] {
            Stmt::Store {
                name,
                leaf: Step::Index(_),
                value: Expr::Call { name: c, .. },
                ..
            } => {
                assert_eq!(name, "a", "writes back into the array slot");
                assert_eq!(c, "@push");
            }
            other => panic!("expected `a[0] = @push(a[0], 1)`, got {other:?}"),
        }
    }

    #[test]
    fn push_on_a_field_of_a_temporary_is_rejected() {
        // `make().a.b.push(x)` is a parse error, never a silent copy.
        let src = "fn main() -> Int64 { make().a.b.push(1)  return 0 }";
        let e = parse(lex(src).unwrap()).unwrap_err();
        assert!(
            e.message.contains("no place to write back to"),
            "{}",
            e.message
        );
    }

    // Function values.

    fn only_arg(p: &Program) -> Expr {
        // The one call argument of `f(<arg>)` in `main`'s first statement.
        match &p.functions.last().unwrap().block().stmts[0] {
            Stmt::Let {
                value: Expr::Call { args, .. },
                ..
            } => args[0].clone(),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[test]
    fn parses_fn_type_in_parameter() {
        let p = parse_src("fn f(g: fn(Int64, Bool) -> Int64) -> Int64 { return 0 }");
        assert_eq!(
            p.functions[0].params[0].ty,
            Type::Fn(vec![Type::Int, Type::Bool], Box::new(Type::Int))
        );
        // `fn()` with no arrow returns Unit.
        let q = parse_src("fn f(g: fn()) -> Int64 { return 0 }");
        assert_eq!(
            q.functions[0].params[0].ty,
            Type::Fn(vec![], Box::new(Type::Unit))
        );
    }

    #[test]
    fn parses_expression_lambda() {
        let p = parse_src(
            "fn f(g: fn(Int64) -> Int64) -> Int64 { return 0 }\n\
                           fn main() -> Int64 { let a = f(x -> x * 2)  return 0 }",
        );
        match only_arg(&p) {
            Expr::Lambda { params, body, .. } => {
                assert_eq!(
                    params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
                    vec!["x"]
                );
                assert!(matches!(body, LambdaBody::Expr(_)));
            }
            other => panic!("expected lambda, got {other:?}"),
        }
    }

    #[test]
    fn parses_block_and_multiparam_and_niladic_lambda() {
        let p = parse_src(
            "fn f(g: fn(Int64, Int64) -> Int64) -> Int64 { return 0 }\n\
                           fn main() -> Int64 { let a = f((x, y) -> { return x + y })  return 0 }",
        );
        match only_arg(&p) {
            Expr::Lambda { params, body, .. } => {
                assert_eq!(
                    params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
                    vec!["x", "y"]
                );
                assert!(matches!(body, LambdaBody::Block(_)));
            }
            other => panic!("expected lambda, got {other:?}"),
        }
        let q = parse_src(
            "fn f(g: fn() -> Int64) -> Int64 { return 0 }\n\
                           fn main() -> Int64 { let a = f(() -> 7)  return 0 }",
        );
        match only_arg(&q) {
            Expr::Lambda { params, .. } => assert!(params.is_empty()),
            other => panic!("expected niladic lambda, got {other:?}"),
        }
    }

    #[test]
    fn lambda_body_precedence_spans_or() {
        // In `x -> a || b` the body is the whole `a || b`.
        let p = parse_src(
            "fn f(g: fn(Bool) -> Bool) -> Int64 { return 0 }\n\
                           fn main() -> Int64 { let a = f(x -> x || false)  return 0 }",
        );
        match only_arg(&p) {
            Expr::Lambda {
                body: LambdaBody::Expr(e),
                ..
            } => {
                assert!(matches!(*e, Expr::Binary { op: BinOp::Or, .. }));
            }
            other => panic!("expected lambda with Or body, got {other:?}"),
        }
    }

    // `if` as an expression.

    #[test]
    fn if_in_expression_position_parses_to_if_expr() {
        // `let x = if ...` produces `IfExpr` with an `else`; a statement `if` stays
        // `Stmt::If`.
        let p = parse_src(
            "fn main() -> Int64 {\n\
                           let x = if true { 1 } else { 2 }\n\
                           if true { print(x) }\n\
                           return x }",
        );
        let f = &p.functions[0];
        match &f.block().stmts[0] {
            Stmt::Let {
                value:
                    Expr::IfExpr {
                        else_branch: Some(_),
                        ..
                    },
                ..
            } => {}
            other => panic!("expected IfExpr let-init, got {other:?}"),
        }
        assert!(
            matches!(f.block().stmts[1], Stmt::If { .. }),
            "bare `if` stays a statement"
        );
    }

    #[test]
    fn else_if_chain_nests_as_if_expr() {
        let p = parse_src(
            "fn main() -> Int64 {\n\
                           let x = if false { 1 } else if false { 2 } else { 3 }\n\
                           return x }",
        );
        let f = &p.functions[0];
        let Stmt::Let {
            value:
                Expr::IfExpr {
                    else_branch: Some(eb),
                    ..
                },
            ..
        } = &f.block().stmts[0]
        else {
            panic!("expected chained IfExpr");
        };
        assert!(
            matches!(**eb, Expr::IfExpr { .. }),
            "`else if` nests as an IfExpr"
        );
    }

    // Module contracts.

    #[test]
    fn contract_parses_value_fn_and_open_rule_members() {
        let src = "export contract Page {
                   /// The page's data.
                   let data: Array<T>
                   /// Head contributions.
                   let head: String = \"\"
                   /// The loader.
                   fn load(id: Int64) -> String
                   fn *(input: String) -> String
                   }";
        let p = parse_src(src);
        let c = &p.contracts[0];
        assert_eq!(c.name, "Page");
        assert!(c.exported);
        assert_eq!(c.members.len(), 4);

        // A member type parameter is open per member: `T` is a Param, not a named
        // type.
        assert!(matches!(
            &c.members[0].kind,
            ContractMemberKind::Value { ty, default: None }
                if ty.array_of() == Some(&Type::Param("T".into()))
        ));
        assert_eq!(c.members[0].type_params(), vec!["T".to_string()]);
        assert!(!c.members[0].optional());

        assert!(c.members[1].optional());
        assert_eq!(c.members[1].spelling(), "String");

        assert_eq!(c.members[2].spelling(), "fn(Int64) -> String");
        assert!(!c.members[2].optional());

        assert!(c.members[3].is_open_rule());
        assert!(c.open_rule().is_some());
    }

    #[test]
    fn contract_member_docs_are_retained() {
        // The LSP shows member docs on completion and hover, so they survive parsing.
        let src = "contract P {
                   /// What this page's data is.
                   let data: String
                   }";
        let p = parse_src(src);
        assert_eq!(
            p.contracts[0].members[0].doc.as_deref(),
            Some("What this page's data is.")
        );
    }

    #[test]
    fn contract_is_a_contextual_keyword_not_a_reserved_word() {
        // `std/web/rpc`, `std/web/connect-rpc`, `std/web/openapi` and `std/web/graphql` take a parameter
        // named `contract`, so the word starts a declaration only as
        // `contract <Ident> {`.
        let src = "fn f(contract: String) -> String {
                   let contract2 = contract
                   return contract2
                   }";
        let p = parse_src(src);
        assert_eq!(p.functions[0].params[0].name, "contract");
        assert!(p.contracts.is_empty());
    }

    #[test]
    fn contract_without_an_open_rule_is_closed() {
        let p = parse_src("contract P { let a: String }");
        assert!(p.contracts[0].open_rule().is_none());
    }

    #[test]
    fn a_broken_contract_recovers_to_the_next_declaration() {
        // Recovery must see `contract` as a top-level starter, or a declaration after
        // a broken one is swallowed.
        let (p, errors) = parse_accum(
            lex("fn a() -> Int64 { return 0 }
contract P { let x }
contract Q { let y: String }
")
            .unwrap(),
        );
        assert!(!errors.is_empty());
        assert_eq!(p.contracts.len(), 1);
        assert_eq!(p.contracts[0].name, "Q");
    }

    #[test]
    fn member_type_parameters_are_single_uppercase_letters_only() {
        // The rule that keeps `Query<T>` open while keeping `Haed` a typo.
        assert!(is_member_type_param("T"));
        assert!(is_member_type_param("R"));
        assert!(is_member_type_param("T1"));
        assert!(!is_member_type_param("Head"));
        assert!(!is_member_type_param("Ta"));
        assert!(!is_member_type_param("t"));
        assert!(!is_member_type_param(""));
    }

    /// An associated type is substituted as the method parses, so `type Output`
    /// must come first; the misordered case gets its own diagnostic.
    #[test]
    fn an_associated_type_is_substituted_and_must_precede_the_methods() {
        let (p, errors) = parse_accum(
            lex("protocol Unwrap { type Output  fn get(self) -> Output }
impl Unwrap for Int64 { type Output = Int64  fn get(self) -> Output { return self } }
")
            .unwrap(),
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(p.protocols[0].assoc, vec![("Output".to_string(), None)]);
        // The protocol keeps `Output` as a type variable; the impl has resolved it.
        assert_eq!(p.protocols[0].methods[0].ret, Type::Param("Output".into()));
        assert_eq!(p.impls[0].methods[0].ret, Type::Int);
        assert_eq!(
            p.impls[0].assoc,
            vec![("Output".to_string(), Arg::Type(Type::Int))]
        );

        let (_, late) = parse_accum(
            lex("protocol Unwrap { type Output  fn get(self) -> Output }
impl Unwrap for Int64 { fn get(self) -> Output { return self }  type Output = Int64 }
")
            .unwrap(),
        );
        assert!(
            late.iter()
                .any(|d| d.message.contains("must be declared before the methods")),
            "{late:?}"
        );
    }
    /// `ns.Age?(5)` is one fallible construction of the dotted name, not a `?` on a
    /// field followed by a stray `(5)`.
    #[test]
    fn namespaced_fallible_construction_parses_as_one_tryconstruct() {
        let p = parse_src("fn main() -> Int64 { return ns.Age?(5) }");
        assert_eq!(p.functions[0].block().stmts.len(), 1);
        match &p.functions[0].block().stmts[0] {
            Stmt::Return {
                value: Some(Expr::TryConstruct { name, args, .. }),
                ..
            } => {
                assert_eq!(name, "ns.Age");
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected TryConstruct ns.Age, got {other:?}"),
        }
    }

    /// The dotted fold fires only when the path continues `?(`.
    #[test]
    fn dotted_paths_without_the_question_stay_postfix() {
        let p = parse_src("fn main() -> Int64 { return ns.f(1) }");
        match &p.functions[0].block().stmts[0] {
            Stmt::Return {
                value: Some(Expr::Call { name, args, .. }),
                ..
            } => {
                assert_eq!(name, "f");
                assert_eq!(args.len(), 2);
            }
            other => panic!("expected method-sugar call, got {other:?}"),
        }
        let p = parse_src("fn main() -> Int64 { return ns.f }");
        match &p.functions[0].block().stmts[0] {
            Stmt::Return {
                value: Some(Expr::Field { field, expr, .. }),
                ..
            } => {
                assert_eq!(field, "f");
                assert!(matches!(expr.as_ref(), Expr::Var { name, .. } if name == "ns"));
            }
            other => panic!("expected field read, got {other:?}"),
        }
    }

    // Refinements under `&`, postfix chains, associated-type alias leaks.

    /// Each postfix link counts toward the grammar's `nest` limit, so a long `a.b.b...b`
    /// chain is refused instead of aborting in a later walk.
    #[test]
    fn a_deep_postfix_chain_hits_the_nest_guard_not_the_stack() {
        let body = format!("let x = s{}.b\n return 0", ".b".repeat(1100));
        let src = format!("fn main() -> Int64 {{ {body} }}");
        let e = parse(lex(&src).unwrap()).unwrap_err();
        assert!(e.message.contains("nesting exceeds"), "{}", e.message);
    }

    /// `fn 9` breaks the protocol after `type Output` installed its alias. In the
    /// next declaration `Output` must be a named type again, not a stale
    /// [`Type::Param`].
    #[test]
    fn a_failed_protocol_does_not_leak_associated_types_into_the_next_decl() {
        let src = "protocol P { type Output  fn 9() -> Output; }\n\
                   type Q = Output";
        let (p, errs) = parse_accum(lex(src).unwrap());
        assert!(!errs.is_empty(), "the broken protocol is still an error");
        let q = p.type_decls.iter().find(|d| d.name == "Q").unwrap();
        assert!(
            matches!(&q.base, Type::Named(n) if n.as_str() == "Output"),
            "got {:?}",
            q.base
        );
    }

    /// The same in an `impl`: `-> 9` fails after `type Out` installed its alias.
    #[test]
    fn a_failed_impl_does_not_leak_associated_types_into_the_next_decl() {
        let src = "type R = { x: Int64 }\n\
                   impl P for R { type Out = Int64  fn bad(self) -> 9 }\n\
                   type S = Out";
        let (p, errs) = parse_accum(lex(src).unwrap());
        assert!(!errs.is_empty(), "the broken impl is still an error");
        let s = p.type_decls.iter().find(|d| d.name == "S").unwrap();
        assert!(
            matches!(&s.base, Type::Named(n) if n.as_str() == "Out"),
            "got {:?}",
            s.base
        );
    }
}
