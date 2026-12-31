//! The runtime checks a row can carry ([`super::St::Check`]).

use std::sync::Arc;

use super::{Arg, Callee, Lit, Name, Place, Rhs, Val};
use crate::ast::{BinOp, Bounds, Capability, Expr, FnId, Function, Stmt, Type, TypeDecl, UnOp};
use crate::rules::rule;
use crate::trap::Rule;
use crate::types::Decls;

/// One runtime check: the trap it raises, what it compares, where, and
/// whether the emitter runs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub rule: Raises,
    pub guard: Guard,
    pub site: Site,
    /// The expression of the row it guards; [`super::Span::NONE`] for a check of no one
    /// expression, such as a loop invariant's or a result clause's.
    pub span: super::Span,
    pub verdict: Verdict,
    /// Why a [`Verdict::Kept`] row stays, written with the verdict
    /// (`vyrn_lower::elide`); [`Why::Unsaid`] for a proved row.
    pub why: Why,
}

impl Check {
    /// Whether a build runs the check: a kept row that is no proof row. A kept
    /// proof row of a program that checks is one the logic kernel proved
    /// ([`Raises::proof`]), so it counts as proved.
    pub fn runs(&self) -> bool {
        self.verdict == Verdict::Kept && self.rule.runs()
    }
}

/// The reason a pass could not prove a check, for `vyrn why --cost` and the
/// editor. A goal is what the check needs, in source form (`` `xs` non-empty ``,
/// `` `i < xs.length` ``), as `vyrn_lower::elide` writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Why {
    /// No pass gave a reason: the row is proved, or no pass ran.
    #[default]
    Unsaid,
    /// The name's value comes from outside the program.
    Input(Name),
    /// The check needs a fact about a call's result: the name it binds, the
    /// function when the call is to a declared one, and the goal.
    Callee(Name, Option<FnId>, Option<Arc<str>>),
    /// The check needs a fact about a parameter: the parameter, the goal, and
    /// the goal as the parameter's `where` clause when the clause grammar can
    /// state it.
    Caller(Name, Arc<str>, Option<Arc<str>>),
    /// A call in the loop may change the name's length.
    Resized(Name),
    /// The name, or the array the check reads, is read from a field, an
    /// element or module state, which the prover keeps no facts about.
    Place(Option<Name>),
    /// The loop moves only this counter, and the goal is over it and names the
    /// loop leaves alone.
    Counter(Name, Option<Arc<str>>),
    /// No rule applies: the goal the prover could not show.
    Unproved(Arc<str>),
    /// The goal reads a sum or difference, bound to this name, that the
    /// prover cannot show stays within `-2^62..=2^62`. It may wrap, so the
    /// prover keeps no fact of it.
    Wraps(Name),
    /// A record `where` rule other than equal lengths.
    Rule,
    /// A guard with no linear form.
    Nonlinear,
    /// The fact walk removes it, and the logic kernel has no proof that the
    /// function never traps without it.
    NoProof,
}

/// What a failed check raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raises {
    /// A row of the trap table.
    Row(Rule),
    /// The `where` failure of the checked record's type, which its
    /// constructor raises ([`crate::trap::validation`]).
    Where,
    /// The failure of a callee's parameter `where` clause
    /// ([`crate::trap::clause`]), which [`Guard::Clause`] carries.
    Clause,
    /// The failure of the function's own result `where` clause
    /// ([`crate::trap::result_clause`]), which [`Guard::Clause`] carries.
    Result,
    /// The failure of a `let`'s `where` clause after a write of its binding
    /// ([`crate::trap::let_clause`]), which [`Guard::Clause`] carries.
    Let,
    /// The measure of the loop on `line`, at least zero after the guard holds
    /// (`start`) or below its value there where a turn ends. [`Guard::Clause`]
    /// carries it as `m >= 0`, with the measure as its `says`. No build runs
    /// it: a program that keeps one is refused.
    Measure { line: usize, start: bool },
    /// The invariant of the loop on `line` where the loop starts (`entry`) or
    /// where a turn ends, which [`Guard::Clause`] carries with the invariant as
    /// its `says`. No build runs it: a program that keeps one is refused.
    Invariant { line: usize, entry: bool },
    /// The promise of the `let` of `binding` on `line` after a write of
    /// `write`, another name it reads, while `binding` is read later, which
    /// [`Guard::Clause`] carries. No build runs it: a program that keeps one
    /// is refused, because the check would sit on a value the write did not
    /// touch.
    Depends {
        line: usize,
        binding: crate::core::Name,
        write: crate::core::Name,
    },
    /// The rule of a record whose field has a value type over another field
    /// ([`crate::ast::TypeDecl::proved`]) of the name `record`, which
    /// [`Guard::Rule`] carries. No build runs it: a program that keeps one is
    /// refused.
    Fields { record: crate::core::Name },
    /// The comparisons of the function's own result clause over the
    /// integer a returned `Some` holds ([`Ensures::payload_over`]), which
    /// [`Guard::Clause`] carries with the clause as its `says`. No build
    /// runs it: a program that keeps one is refused.
    Payload,
    /// The access of an array that the turns of a `Lanes` loop write, at an
    /// element of the turn's own window, which [`Guard::Clause`] carries with
    /// the window as its `says`. No build runs it: a program that keeps one is
    /// refused.
    Lane,
    /// The read, in a `Lanes` loop, of an array no turn writes, at an element near the turn's
    /// own, which [`Guard::Clause`] carries. No build runs it, and a kept one refuses nothing:
    /// a thread then gets the whole array and not the part its turns read.
    Near,
}

impl Raises {
    /// The census name, for a diagnostic and the records.
    pub fn census(self) -> &'static str {
        match self {
            Raises::Row(r) => r.census(),
            Raises::Where => "where",
            Raises::Clause => "where-arg",
            Raises::Result => "where-result",
            Raises::Let => "where-let",
            Raises::Invariant { .. } => "invariant",
            Raises::Measure { .. } => "measure",
            Raises::Depends { .. } => "depends",
            Raises::Fields { .. } => "fields",
            Raises::Payload => "where-some",
            Raises::Lane => "lane",
            Raises::Near => "near",
        }
    }

    /// Whether the row is a proof: no build runs it, and a program that keeps
    /// one is refused unless the logic kernel proves its body never traps
    /// (`vyrn_lower::vcgen`).
    pub fn proof(self) -> bool {
        matches!(
            self,
            Raises::Invariant { .. }
                | Raises::Measure { .. }
                | Raises::Depends { .. }
                | Raises::Fields { .. }
                | Raises::Payload
                | Raises::Lane
        )
    }

    /// Whether some build runs the row where no pass proves it.
    pub fn runs(self) -> bool {
        !self.proof() && self != Raises::Near
    }
}

/// What a pass decided about a check. `vyrn_lower::check::state` states every row
/// [`Verdict::Kept`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The emitter runs the check.
    Kept,
    /// A pass proved the check cannot fail, and the emitter runs nothing.
    Proved,
}

/// What a check compares. The check traps when the condition fails.
#[derive(Debug, Clone, PartialEq)]
pub enum Guard {
    /// `0 <= i < length(base)`.
    Index(Place, Val),
    /// `0 <= i` and `i + span <= length(base)`: a SIMD load or store of
    /// `span` elements.
    Span(Place, Val, i64),
    /// `0 <= from <= to <= length(s)`: `bytes(s, from, to)`.
    Range(Val, Val, Val),
    /// The divisor is not zero.
    NonZero(Val),
    /// Not the minimum of a signed width over `-1`: the dividend, the
    /// divisor, and the width in bits.
    NoOverflow(Val, Val, u8),
    /// `0 <= k < n`: a shift amount below the width, a vector's lane below its
    /// count.
    Below(Val, u8),
    /// The record name satisfies its type's `where` rule: the row after the
    /// check calls the type's constructor on it.
    Rule(Name),
    /// The name satisfies the `where` rule of the validated integer type
    /// named: the row after the check constructs the type from it
    /// ([`scalar_arg`]).
    Scalar(Name, String),
    /// The arguments of the call row after the check satisfy one parameter's
    /// `where` clause, the value of the `return` after it satisfies the
    /// function's result clause, or the binding the row before it wrote
    /// satisfies its `let`'s clause: each comparison holds. `says` is the sentence a failure prints.
    /// Unlike every other check, it runs where it stands: its operands are
    /// names and literals the row after it reads.
    /// A result clause with `||` holds where one case of `or` holds besides
    /// `atoms`; `or` is empty for every other clause. `products` is never
    /// checked at run time ([`Product`]).
    Clause {
        atoms: Vec<Atom>,
        or: Vec<Vec<Atom>>,
        products: Vec<Product>,
        says: std::sync::Arc<str>,
    },
}

/// Where a check stands in the source: the line of the row it guards and the
/// check's position among the checks of that line in its body, from 0.
///
/// The pair names the same check in every compile of the same source, and
/// with the body's file and name it names one check in the program. The AST
/// states no column for an operator or a call, so the ordinal stands in for
/// one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Site {
    pub line: usize,
    pub ordinal: u32,
}

/// A function's result `where` clause: a guarantee every return checks and
/// every direct caller assumes. A parameter's clause is a requirement, the
/// other way round, with its own form ([`clauses`]), so neither reads as the
/// other.
#[derive(Debug, Clone, PartialEq)]
pub struct Ensures {
    /// The cases, one of which holds, each a conjunction of comparisons
    /// over `Name(0)` for the result, `Name(k + 1)` for parameter `k` where a
    /// return stands, and `Name(1 + params + k)` for `old(..)` of the `modify`
    /// parameter `k`; read only through [`Ensures::over`]. A clause without
    /// `||` is one case.
    /// The conjunction of a clause without `||`; empty where `or` holds the
    /// cases.
    atoms: Vec<Atom>,
    or: Vec<Vec<Atom>>,
    /// The comparisons that multiply values, outside every case.
    products: Vec<Product>,
    /// The comparisons over the integer a `Some` result holds
    /// ([`PAYLOAD`]), outside every case. A `None` holds each. Nothing
    /// checks one at run time, so a body that cannot show one at a return
    /// is refused.
    payload: Vec<Atom>,
    /// Each implication between comparisons, the premises and what holds
    /// under them, outside every case. Nothing checks one at run time: a
    /// return that cannot show one is refused ([`implications`]).
    guarded: Vec<(Vec<Atom>, Vec<Atom>)>,
    /// The clause in source form, which a refusal of a payload comparison
    /// quotes; `None` where it compares no payload, which allocates nothing.
    pub clause: Option<Arc<str>>,
    /// How many parameters the function takes.
    params: usize,
    /// The sentence a failure prints ([`crate::trap::result_clause`]).
    pub says: Arc<str>,
    /// The clause's line, where the check of a body that falls off its end
    /// stands.
    pub line: usize,
}

/// One comparison a parameter's `where` clause states, `l op r`: `op` is a
/// comparison operator, and both sides are of the integer type `ty`.
#[derive(Debug, Clone, PartialEq)]
pub struct Atom {
    pub l: Side,
    pub op: BinOp,
    pub r: Side,
    pub ty: Type,
}

/// A comparison of a result clause or a loop invariant that multiplies two
/// values, `sum op 0`, where `sum` adds each factor times the product of its
/// operands; its names are numbered as an [`Atom`]'s. Only a function with a
/// `proof` block states one, and only `vyrn_lower::vcgen` reads it: nothing
/// checks it at run time, so the function is refused unless `vcgen` proves
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct Product {
    pub sum: Vec<(i64, Vec<Operand>)>,
    pub op: BinOp,
}

/// `terms`, each a factor of operands, as a sum in source form, each name as
/// `name` spells it.
fn sum_said<'a>(
    terms: impl Iterator<Item = (i64, &'a [Operand])>,
    name: &dyn Fn(Name) -> String,
) -> String {
    let mut out = String::new();
    for (k, m) in terms {
        out += match (out.is_empty(), k < 0) {
            (true, true) => "-",
            (true, false) => "",
            (false, true) => " - ",
            (false, false) => " + ",
        };
        let mut factors: Vec<String> = m.iter().map(|o| o.said(name)).collect();
        if k.unsigned_abs() != 1 || factors.is_empty() {
            factors.insert(0, k.unsigned_abs().to_string());
        }
        out += &factors.join(" * ");
    }
    match out.is_empty() {
        true => "0".to_string(),
        false => out,
    }
}

impl Product {
    /// The comparison in source form, no side with a negative term, each
    /// name as `name` spells it.
    pub fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let side = |more: bool| {
            let terms = self.sum.iter().filter(move |(k, _)| (*k > 0) == more);
            sum_said(
                terms.map(move |(k, m)| (if more { *k } else { k.saturating_neg() }, &m[..])),
                name,
            )
        };
        let op = crate::parser::binop_text(self.op);
        format!("{} {op} {}", side(true), side(false))
    }

    /// The comparison with each operand replaced by `by`'s answer.
    fn map(&self, by: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Product> {
        let each =
            |(k, m): &(i64, Vec<Operand>)| Some((*k, m.iter().map(by).collect::<Option<_>>()?));
        Some(Product {
            sum: self.sum.iter().map(each).collect::<Option<_>>()?,
            op: self.op,
        })
    }

    /// The comparison with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Product> {
        self.map(&|o| {
            let of = match &o.of {
                Val::Name(k) => by(k.index())?,
                lit => lit.clone(),
            };
            let part = o.part.clone();
            Some(Operand { of, part })
        })
    }
}

/// A side of an [`Atom`]: the sum of its operands, each times its literal
/// factor. A clause states a fact of mathematical integers, so a run-time
/// check of a side that is no lone operand fails where the sum leaves
/// `Int64`, the only type such a side has. A side has at least one operand;
/// a lone operand allocates nothing.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    pub first: (i64, Operand),
    pub rest: Vec<(i64, Operand)>,
}

impl Side {
    /// The side's operand when it is one operand with factor 1.
    pub fn alone(&self) -> Option<&Operand> {
        match (&self.first, self.rest.is_empty()) {
            ((1, o), true) => Some(o),
            _ => None,
        }
    }

    fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let terms = self.terms();
        sum_said(terms.map(|(k, o)| (*k, std::slice::from_ref(o))), name)
    }

    /// Each operand with its factor, the first first.
    pub fn terms(&self) -> impl Iterator<Item = &(i64, Operand)> {
        std::iter::once(&self.first).chain(&self.rest)
    }

    fn terms_mut(&mut self) -> impl Iterator<Item = &mut (i64, Operand)> {
        std::iter::once(&mut self.first).chain(&mut self.rest)
    }

    /// The sum of the terms `first` and `rest`.
    pub fn sum(first: (i64, Operand), rest: impl Into<Vec<(i64, Operand)>>) -> Side {
        Side {
            first,
            rest: rest.into(),
        }
    }

    fn one(o: Operand) -> Side {
        Side {
            first: (1, o),
            rest: Vec::new(),
        }
    }

    /// Adds `t` to the side `s`, or makes `s` of it alone.
    fn push(s: &mut Option<Side>, t: (i64, Operand)) {
        match s {
            Some(s) => s.rest.push(t),
            None => {
                *s = Some(Side {
                    first: t,
                    rest: Vec::new(),
                })
            }
        }
    }

    /// The side with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Side> {
        self.at(&|k| Some(Operand::of(by(k)?)))
    }

    /// The side with each name replaced by `by`'s operand: a field of a
    /// name replaced by a name stays that field, and a name replaced by a
    /// field becomes it. A field of a field is none ([`Operand::part`]).
    pub fn at(&self, by: &dyn Fn(usize) -> Option<Operand>) -> Option<Side> {
        self.map(&|o| match &o.of {
            Val::Name(k) => {
                let a = by(k.index())?;
                match (a.part, &o.part) {
                    (p, None) => Some(Operand { of: a.of, part: p }),
                    (None, p) => Some(Operand {
                        of: a.of,
                        part: p.clone(),
                    }),
                    (Some(_), Some(_)) => None,
                }
            }
            _ => Some(o.clone()),
        })
    }

    /// The side with each operand replaced by `by`'s answer.
    fn map(&self, by: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Side> {
        let each = |(f, o): &(i64, Operand)| Some((*f, by(o)?));
        Some(Side {
            first: each(&self.first)?,
            rest: self.rest.iter().map(each).collect::<Option<_>>()?,
        })
    }
}

/// A bounded quantifier of a loop invariant or a result clause, `all(k in
/// lo..hi, P)`, or `any(..)` where `any`: `P` holds for each `Int64` `k` with
/// `lo <= k < hi`, or for one. `P` is a conjunction of comparisons over
/// [`Arm`]s; its names are numbered as an [`Atom`]'s. Nothing checks one at
/// run time, so `vyrn_lower::vcgen` proves the body that states one, or the
/// body is refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Bounded {
    /// What a result clause guards the quantifier by: it holds where the
    /// result is so.
    pub when: Option<Answer>,
    /// The comparisons `C` of `C ==> q`: the quantifier holds where each
    /// does.
    pub pre: Vec<Atom>,
    pub any: bool,
    pub lo: Side,
    pub hi: Side,
    pub atoms: Vec<(Arms, BinOp, Arms)>,
    pub says: Arc<str>,
}

/// What a result is where a guarded quantifier of its clause holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// `value ==>`, or `!value ==>`, of a `Bool`.
    Bool(bool),
    /// `value == N ==>`, the variant of an enum.
    Variant(String),
}

/// A sum of [`Arm`]s, each with its factor.
pub type Arms = Vec<(i64, Arm)>;

/// A term of a quantifier's comparison.
#[derive(Debug, Clone, PartialEq)]
pub enum Arm {
    /// The bound name.
    Bound,
    /// An operand that does not read the bound name.
    Of(Operand),
    /// The element of the array at the index.
    At(Operand, Arms),
    /// A call of the function linked under the name, at the type
    /// arguments, that answers `Bool`: `1` where it holds, else `0`. Each
    /// argument is the bound name, an element or an operand, of any type.
    Call(String, Vec<crate::ast::Bound>, Vec<Arm>),
}

impl Bounded {
    /// The type arguments of each call that writes none, as its arguments
    /// give them: `callee` answers the type parameters and the parameters'
    /// types of a function, `ty` the type of a name.
    pub fn solve(
        &mut self,
        callee: &dyn Fn(&str) -> Option<(Vec<String>, Vec<Type>)>,
        ty: &dyn Fn(Name) -> Option<Type>,
    ) {
        let named = |o: &Operand| match (&o.of, &o.part) {
            (Val::Name(n), None) => ty(*n),
            _ => None,
        };
        let of = |t: &Arm| match t {
            Arm::Bound => Some(Type::Int),
            Arm::Of(o) => named(o),
            Arm::At(xs, _) => named(xs)?.array_of().cloned(),
            Arm::Call(..) => None,
        };
        for (l, _, r) in &mut self.atoms {
            for (_, t) in l.iter_mut().chain(r) {
                let Arm::Call(n, ts, xs) = t else { continue };
                if !ts.is_empty() {
                    continue;
                }
                let Some((params, tys)) = callee(n) else {
                    continue;
                };
                let mut sub = std::collections::HashMap::new();
                for (p, x) in tys.iter().zip(&*xs) {
                    if let Some(x) = of(x) {
                        crate::types::solve_param(p, &x, &mut sub);
                    }
                }
                let solved = params.iter().map(|p| sub.get(p).cloned());
                if let Some(solved) = solved.collect::<Option<Vec<_>>>() {
                    *ts = solved;
                }
            }
        }
    }

    /// The quantifier in an instance of its function: each call it makes at
    /// the type arguments `subst` gives.
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        fn arm(t: &mut Arm, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
            match t {
                Arm::Call(_, ts, xs) => {
                    for t in ts {
                        *t = crate::types::substitute_bound(t, subst);
                    }
                    xs.iter_mut().for_each(|x| arm(x, subst));
                }
                Arm::At(_, i) => i.iter_mut().for_each(|(_, t)| arm(t, subst)),
                Arm::Bound | Arm::Of(_) => {}
            }
        }
        for (l, _, r) in &mut self.atoms {
            l.iter_mut().chain(r).for_each(|(_, t)| arm(t, subst));
        }
    }

    /// The quantifier with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Bounded> {
        let name = |o: &Operand| Some(Side::one(o.clone()).with(by)?.first.1);
        fn arms(a: &Arms, name: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Arms> {
            a.iter().map(|(k, t)| Some((*k, arm(t, name)?))).collect()
        }
        fn arm(t: &Arm, name: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Arm> {
            Some(match t {
                Arm::Bound => Arm::Bound,
                Arm::Of(o) => Arm::Of(name(o)?),
                Arm::At(o, i) => Arm::At(name(o)?, arms(i, name)?),
                Arm::Call(n, ts, xs) => Arm::Call(
                    n.clone(),
                    ts.clone(),
                    xs.iter().map(|x| arm(x, name)).collect::<Option<_>>()?,
                ),
            })
        }
        let atoms = (self.atoms.iter())
            .map(|(l, op, r)| Some((arms(l, &name)?, *op, arms(r, &name)?)))
            .collect::<Option<_>>()?;
        let pre = (self.pre.iter())
            .map(|a| a.with(by))
            .collect::<Option<_>>()?;
        Some(Bounded {
            lo: self.lo.with(by)?,
            hi: self.hi.with(by)?,
            atoms,
            pre,
            ..self.clone()
        })
    }
}

impl Bounded {
    /// The atom the quantifier states of every element of the result,
    /// `all(k in 0..value.length, f(value[k], ..))`, and the position of the
    /// element in it, where the atom holds the result itself, a placeholder
    /// no reader takes. `None` for any other quantifier.
    pub fn each(&self) -> Option<(Opaque, usize)> {
        let result = Operand::of(Val::Name(Name(0)));
        let whole = !self.any
            && self.when.is_none()
            && self.pre.is_empty()
            && self.lo.alone() == Some(&Operand::of(Val::Lit(Lit::Int(0))))
            && self.hi == length(0);
        let [(call, op, _)] = &self.atoms[..] else {
            return None;
        };
        // A call's truth compares with a literal ([`holds`]).
        let [(1, Arm::Call(name, types, args))] = &call[..] else {
            return None;
        };
        let element = |a: &Arm| matches!(a, Arm::At(xs, i) if *xs == result && matches!(i[..], [(1, Arm::Bound)]));
        let mut at = args.iter().enumerate().filter(|(_, a)| element(a));
        let (key, _) = at.next().filter(|_| whole)?;
        let args = (args.iter().enumerate())
            .map(|(i, a)| match a {
                _ if i == key => Some(Term::Side(Side::one(result.clone()))),
                Arm::Of(o) => Some(Term::Side(Side::one(o.clone()))),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let atom = Opaque {
            neg: *op == BinOp::LtEq,
            head: Head::Call(name.clone(), types.clone()),
            args,
        };
        Some((atom, key))
    }
}

/// `e` as a bounded quantifier of the clause `of`; `None` where it is none.
fn bounded(of: Of, e: &Expr, decls: &dyn Decls) -> Result<Option<Bounded>, crate::rules::Rule> {
    let Expr::Bounded {
        any,
        var,
        lo,
        hi,
        body,
        ..
    } = e
    else {
        return Ok(None);
    };
    let mut parts = Vec::new();
    split(body, &mut parts);
    let atoms = (parts.into_iter())
        .map(|p| holds(of, p, false, var, decls))
        .collect::<Result<_, _>>()?;
    let int = |x: &Expr| {
        let (mut s, mut ty) = (None, None);
        side(of, x, 1, decls, &mut s, &mut ty)?;
        match (s, ty) {
            (Some(s), None | Some(Type::Int)) => Ok(s),
            _ => Err(of.form()),
        }
    };
    Ok(Some(Bounded {
        when: None,
        pre: Vec::new(),
        any: *any,
        lo: int(lo)?,
        hi: int(hi)?,
        atoms,
        says: spelled(e).into(),
    }))
}

/// `e`, a part of a quantifier of the clause `of` that binds `var` under
/// `neg`: a comparison, or a call that answers `Bool`, as the comparison of
/// its value with `1`, or with `0` where `neg`.
fn holds(
    of: Of,
    e: &Expr,
    neg: bool,
    var: &str,
    decls: &dyn Decls,
) -> Result<(Arms, BinOp, Arms), crate::rules::Rule> {
    let (name, type_args, args) = match e {
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => return holds(of, expr, !neg, var, decls),
        Expr::Binary { op, lhs, rhs, .. } if op.compare().is_some() => {
            let op = if neg { negated(*op) } else { *op };
            return Ok((
                arms(of, lhs, var, 1, decls)?,
                op,
                arms(of, rhs, var, 1, decls)?,
            ));
        }
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } if name != OLD && name != DECREASES && name != AT => (name, type_args, args),
        _ => return Err(of.form()),
    };
    let arg = |a: &Expr| match a {
        Expr::Var { name, .. } if name == var => Ok(Arm::Bound),
        Expr::Var { name, .. } => {
            let (j, _) = sibling(of, name, false)?;
            Ok(Arm::Of(Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            }))
        }
        Expr::Call { name, args, .. } if name == AT => {
            let [Expr::Var { name: xs, .. }, i] = args.as_slice() else {
                return Err(of.form());
            };
            let (j, _) = sibling(of, xs, false)?;
            let xs = Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            };
            // The index is an `Int64` sum of the bound name, names, lengths
            // and literals, as `k - 1` or `xs.length - 1`.
            let at = arms(of, i, var, 1, decls)?;
            if at
                .iter()
                .any(|(_, a)| !matches!(a, Arm::Bound | Arm::Of(_)))
            {
                return Err(of.form());
            }
            Ok(Arm::At(xs, at))
        }
        _ => Err(of.form()),
    };
    let args = args.iter().map(arg).collect::<Result<_, _>>()?;
    let ts = type_args.iter().cloned().map(Into::into).collect();
    let lit = |v: i64| {
        let o = Operand {
            of: Val::Lit(Lit::Int(v)),
            part: None,
        };
        vec![(1, Arm::Of(o))]
    };
    let call = vec![(1, Arm::Call(name.clone(), ts, args))];
    Ok(match neg {
        false => (call, BinOp::GtEq, lit(1)),
        true => (call, BinOp::LtEq, lit(0)),
    })
}

/// `e` times `k`, one side of a comparison of a quantifier of the clause
/// `of` that binds `var`: a sum of the bound name, elements `xs[i]` with an
/// index sum `i`, and `Int64` sums that do not read `var`.
fn arms(
    of: Of,
    e: &Expr,
    var: &str,
    k: i64,
    decls: &dyn Decls,
) -> Result<Arms, crate::rules::Rule> {
    let mut reads = false;
    crate::ast::each_expr_in(e, &mut |x| {
        reads |= matches!(x, Expr::Var { name, .. } if name == var);
        !reads
    });
    let neg = |k: i64| k.checked_neg().ok_or_else(|| of.form());
    let at = matches!(e, Expr::Call { name, .. } if name == AT);
    match e {
        _ if !reads && !at => {
            let (mut s, mut ty) = (None, None);
            side(of, e, k, decls, &mut s, &mut ty)?;
            match (s, ty) {
                (Some(s), None | Some(Type::Int)) => {
                    Ok(s.terms().map(|(f, o)| (*f, Arm::Of(o.clone()))).collect())
                }
                _ => Err(of.form()),
            }
        }
        Expr::Var { .. } => Ok(vec![(k, Arm::Bound)]),
        Expr::Call { name, args, .. } if name == AT => {
            let [Expr::Var { name: xs, .. }, i] = args.as_slice() else {
                return Err(of.form());
            };
            let (j, ty) = sibling(of, xs, false)?;
            if crate::types::resolve(ty, decls).elem() != Some(&Type::Int) {
                return Err(of.form());
            }
            let xs = Operand {
                of: Val::Name(Name(j as u32)),
                part: None,
            };
            Ok(vec![(k, Arm::At(xs, arms(of, i, var, 1, decls)?))])
        }
        Expr::Binary {
            op: op @ (BinOp::Add | BinOp::Sub),
            lhs,
            rhs,
            ..
        } => {
            let r = match op {
                BinOp::Add => k,
                _ => neg(k)?,
            };
            Ok([arms(of, lhs, var, k, decls)?, arms(of, rhs, var, r, decls)?].concat())
        }
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => arms(of, expr, var, neg(k)?, decls),
        _ => Err(of.form()),
    }
}

/// An operand of an [`Atom`]: the value `of`, or the `part` of it a read
/// gives: `length`, `byteLength`, an integer field, or the length of an
/// array or String field, spelled `f.length` or `f.byteLength`.
#[derive(Debug, Clone, PartialEq)]
pub struct Operand {
    pub of: Val,
    pub part: Option<String>,
}

impl Operand {
    /// The operand in source form, a name as `name` spells it.
    fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let of = match &self.of {
            Val::Name(n) => name(*n),
            Val::Lit(Lit::Int(v)) => v.to_string(),
            Val::Lit(Lit::Bool(b)) => b.to_string(),
            Val::Lit(l) => format!("{l:?}"),
        };
        match self.part.as_deref() {
            None => of,
            Some(p) => match payload_of(p) {
                Some((c, i)) => format!("the {c}({i}) of {of}"),
                None => format!("{of}.{p}"),
            },
        }
    }

    /// The value `v` itself, no part of it.
    pub fn of(v: Val) -> Operand {
        Operand { of: v, part: None }
    }
}

/// An atom of a clause the integer prover does not decide: a call of a
/// declared function that answers `Bool`, or a comparison a side of which
/// reads an element `xs[i]`; negated where `neg`. Nothing checks one at run
/// time. The fact judgment carries it from callee to caller by substitution
/// and drops it where a row writes one of its names
/// (`vyrn_lower::fact_flow`). Its names are numbered as an [`Atom`]'s.
#[derive(Debug, Clone, PartialEq)]
pub struct Opaque {
    pub neg: bool,
    pub head: Head,
    pub args: Vec<Term>,
}

/// What an [`Opaque`] atom applies to its arguments.
#[derive(Debug, Clone, PartialEq)]
pub enum Head {
    /// A call of the function linked under the name, at the type arguments.
    Call(String, Vec<crate::ast::Bound>),
    /// A comparison of the two arguments.
    Compare(BinOp),
    /// The argument is the variant of its enum, which holds `arity`
    /// values: `value == C(y1, .., yn)` or `value == N`, the premise of an
    /// implication of a result clause ([`variant_premise`]).
    Is { variant: String, arity: usize },
}

/// An argument of an [`Opaque`] atom.
#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    /// A name or a part of one, of any type, or an integer sum.
    Side(Side),
    /// The element of the array at the index.
    At(Operand, Side),
    /// The value at the position the variant holds that the premise
    /// `value == C(y1, .., yn)` of an implication names: the `y` of its
    /// conclusion at that position ([`PAYLOAD`]).
    Payload(Operand, usize),
    /// The elements `arr[from + k]` for `k` in `0..len`, `k` other than
    /// `skip`: one side of `all(k in 0..len, k != skip ==> xs[from + k] ==
    /// ys[k])`, a comparison of two arrays element for element ([`window`]).
    /// No `from` is `0`.
    Window {
        arr: Operand,
        from: Option<Side>,
        len: Side,
        skip: Option<Side>,
    },
}

impl Term {
    /// The term with each name replaced as [`Side::at`] replaces it.
    fn at(&self, by: &dyn Fn(usize) -> Option<Operand>) -> Option<Term> {
        let name = |o: &Operand| Some(Side::one(o.clone()).at(by)?.first.1);
        let opt = |s: &Option<Side>| match s {
            Some(s) => s.at(by).map(Some),
            None => Some(None),
        };
        Some(match self {
            Term::Side(s) => Term::Side(s.at(by)?),
            Term::At(o, i) => Term::At(name(o)?, i.at(by)?),
            Term::Payload(o, i) => Term::Payload(name(o)?, *i),
            Term::Window {
                arr,
                from,
                len,
                skip,
            } => Term::Window {
                arr: name(arr)?,
                from: opt(from)?,
                len: len.at(by)?,
                skip: opt(skip)?,
            },
        })
    }

    /// Whether an operand of the term reads the name `n`.
    pub fn reads(&self, n: Name) -> bool {
        let named = |o: &Operand| o.of == Val::Name(n);
        let side = |s: &Side| s.terms().any(|(_, o)| named(o));
        match self {
            Term::Side(s) => side(s),
            Term::At(o, i) => named(o) || side(i),
            Term::Payload(o, _) => named(o),
            Term::Window {
                arr,
                from,
                len,
                skip,
            } => {
                named(arr) || [from, skip].iter().any(|s| s.as_ref().is_some_and(side)) || side(len)
            }
        }
    }
}

/// `when ==> then` in a result clause: where every atom of `when` holds at
/// a call, the caller holds every atom of `then`. Both are conjunctions of
/// opaque atoms over [`Ensures`]' names. A type parameter of the
/// declaration that no argument fixes stays a [`Type::Param`] as a whole
/// type argument of a call, and ranges over each instance the caller's
/// atoms name (`vyrn_lower::fact_flow`).
#[derive(Debug, Clone, PartialEq)]
pub struct Implied {
    pub when: Vec<Stated>,
    pub then: Vec<Stated>,
    pub says: Arc<str>,
}

impl Implied {
    /// The variant `when` names and the values it holds, where it is
    /// `value == C(y1, .., yn)` or `value == N` alone ([`Head::Is`]).
    pub fn variant(when: &[Stated]) -> Option<(&str, usize)> {
        let [s] = when else { return None };
        let (Head::Is { variant, arity }, [Term::Side(v)], false) =
            (&s.atom.head, &s.atom.args[..], s.atom.neg)
        else {
            return None;
        };
        let value = Operand {
            of: Val::Name(Name(0)),
            part: None,
        };
        (v.alone() == Some(&value)).then_some((variant.as_str(), *arity))
    }
}

/// What `e`, the premise of a quantifier of the result clause `of`, says the
/// result is, and the names it gives what the variant holds; `None` where it
/// says anything else.
fn answer(of: Of, e: &Expr, decls: &dyn Decls) -> Option<(Answer, Vec<String>)> {
    let bool = |yes: bool| (Answer::Bool(yes), Vec::new());
    let value = |e: &Expr| matches!(e, Expr::Var { name, .. } if name == "value");
    let of_bool = || crate::types::resolve(of.subject(), decls) == Type::Bool;
    match e {
        e if value(e) => of_bool().then(|| bool(true)),
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } if value(expr) => of_bool().then(|| bool(false)),
        e => match variant_premise(of, e, decls)? {
            (
                Opaque {
                    head: Head::Is { variant, .. },
                    ..
                },
                ys,
            ) => Some((Answer::Variant(variant), ys)),
            _ => None,
        },
    }
}

/// `value == C(y1, .., yn)` or `value == N`, `e` the premise of an
/// implication of the result clause `of` whose type is an enum, `C` a variant
/// of it with `n` values and `N` one with none: the atom that the result is
/// the variant, and the distinct names `y1, .., yn`, which no parameter
/// takes, that the conclusion reads as the values `C` holds ([`PAYLOAD`]).
/// `None` where `e` is no such premise.
fn variant_premise(of: Of, e: &Expr, decls: &dyn Decls) -> Option<(Opaque, Vec<String>)> {
    let Expr::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
        ..
    } = e
    else {
        return None;
    };
    if !matches!(&**lhs, Expr::Var { name, .. } if name == "value") {
        return None;
    }
    let Type::Enum(vs) = crate::types::resolve(of.subject(), decls) else {
        return None;
    };
    let (c, binders) = match &**rhs {
        Expr::Var { name, .. } => (name, Vec::new()),
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } if type_args.is_empty() => {
            let each = args.iter().map(|a| match a {
                Expr::Var { name: y, .. } => Some(y.clone()),
                _ => None,
            });
            (name, each.collect::<Option<Vec<_>>>()?)
        }
        _ => return None,
    };
    let v = vs.iter().find(|v| v.name == *c)?;
    let fresh =
        |(i, y): (usize, &String)| !binders[..i].contains(y) && sibling(of, y, false).is_err();
    if v.payload.len() != binders.len() || !binders.iter().enumerate().all(fresh) {
        return None;
    }
    let atom = Opaque {
        neg: false,
        head: Head::Is {
            variant: c.clone(),
            arity: binders.len(),
        },
        args: vec![Term::Side(one(0))],
    };
    Some((atom, binders))
}

/// `e` with each read of a name of `ys` read as the value the result's
/// variant `c` holds at its position: [`payload_read_of`].
fn bind_payload(e: &Expr, c: &str, ys: &[String]) -> Expr {
    let mut q = e.clone();
    crate::project::walk_bare(&mut q, &mut |x| {
        if let Expr::Var { name, line, .. } = x {
            if let Some(i) = ys.iter().position(|y| y == name) {
                *x = payload_read_of(c, i, ys.len(), *line);
            }
        }
    });
    q
}

/// The quantifier `e` with each read of a name of `ys` read as what the
/// result's variant `c` holds ([`bind_payload`]); in its body the name it
/// binds is its own. `None` where `e` is none or `ys` is empty.
fn bind_held(e: &Expr, c: &str, ys: &[String]) -> Option<Expr> {
    if ys.is_empty() || !matches!(e, Expr::Bounded { .. }) {
        return None;
    }
    let mut q = e.clone();
    let Expr::Bounded {
        var, lo, hi, body, ..
    } = &mut q
    else {
        return None;
    };
    let inner: Vec<String> = (ys.iter())
        .map(|y| if y == var { String::new() } else { y.clone() })
        .collect();
    for (part, ys) in [(lo, ys), (hi, ys), (body, &inner)] {
        **part = bind_payload(part, c, ys);
    }
    Some(q)
}

/// `@some(value, C, i, n)`: the value the variant `c` of the result, which
/// holds `n` values, holds at position `i` ([`PAYLOAD`]).
pub fn payload_read_of(c: &str, i: usize, n: usize, line: usize) -> Expr {
    let args = vec![
        Expr::var("value", line),
        Expr::var(c, line),
        Expr::int(i as i64),
        Expr::int(n as i64),
    ];
    Expr::call(PAYLOAD, args, line)
}

/// The name a refusal spells the value at position `i` of a variant of `n`
/// values by, as in `value == C(y1, y2) ==> ..`.
fn payload_name(i: i64, n: i64) -> String {
    match n {
        1 => "y".to_string(),
        _ => format!("y{}", i + 1),
    }
}

/// The variant and arity a read of [`PAYLOAD`] names.
fn payload_variant(e: &Expr) -> Option<(&str, i64)> {
    match e {
        Expr::Call { name, args, .. } if name == PAYLOAD => match args.as_slice() {
            [_, Expr::Var { name: c, .. }, _, Expr::Int(n, _)] => Some((c.as_str(), *n)),
            _ => None,
        },
        _ => None,
    }
}

/// The clause `e` as a program writes it: each run of conjuncts that reads
/// the values of one variant `C` of the result as the implication `value ==
/// C(y1, .., yn) ==> ..` that states it.
fn spelled_clause(e: &Expr) -> String {
    let mut parts = Vec::new();
    split(e, &mut parts);
    let read = |p: &Expr| {
        let mut at: Option<(String, i64)> = None;
        crate::ast::each_expr_in(p, &mut |x| {
            if at.is_none() {
                at = payload_variant(x).map(|(c, n)| (c.to_string(), n));
            }
            at.is_none()
        });
        at
    };
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let Some((c, n)) = read(parts[i]) else {
            out.push(spelled(parts[i]));
            i += 1;
            continue;
        };
        let mut run = vec![spelled(parts[i])];
        i += 1;
        while i < parts.len() && read(parts[i]).is_some_and(|r| r.0 == c && r.1 == n) {
            run.push(spelled(parts[i]));
            i += 1;
        }
        let ys: Vec<String> = (0..n).map(|k| payload_name(k, n)).collect();
        let head = match n {
            0 => format!("value == {c}"),
            _ => format!("value == {c}({})", ys.join(", ")),
        };
        out.push(format!("{head} ==> {}", run.join(" && ")));
    }
    out.join(" && ")
}

/// The operand part of `@some(value, C, i)` ([`payload_of`]).
pub fn payload_part(c: &str, i: usize) -> String {
    format!("{PAYLOAD}:{c}:{i}")
}

/// The variant and the position a [`payload_part`] names.
pub fn payload_of(part: &str) -> Option<(&str, usize)> {
    let (c, i) = part
        .strip_prefix(PAYLOAD)?
        .strip_prefix(':')?
        .rsplit_once(':')?;
    Some((c, i.parse().ok()?))
}

/// `forall j: K, j != k ==> f(s, j) == f(old(s), j)` in a result clause,
/// where `s` is a `modify` parameter: a call keeps each atom of `f` over its
/// argument for `s` at a key other than the one it passes for `k`. `atom` is
/// `f(s, k)` over [`Ensures`]' names, and `key` the position of `k` in it.
/// Without the guard, `forall j: K, f(s, j) == f(old(s), j)` (`every`), a
/// call keeps each atom of `f` over `s` at any key, and `atom`'s argument at
/// `key` is `s` itself, a placeholder no reader takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub atom: Opaque,
    pub key: usize,
    pub every: bool,
}

/// `forall j: K, f(s, j) ==> to` in a result clause: what holds at each `j`
/// where `f(s, j)` holds before the call. `from` is `f(s, j)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Carry {
    pub from: Keyed,
    pub to: To,
    pub says: Arc<str>,
}

/// What a [`Carry`] states at `j`.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// `g(value, j)`.
    Holds(Keyed),
    /// `any(i in 0..value.length, value[i] == j)`: `j` is an element of the
    /// result.
    Element,
}

/// An atom of a call at any key: the call, with `0` where the key goes, and
/// the key's position.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyed {
    pub atom: Opaque,
    pub key: usize,
}

impl Carry {
    /// The clause in source form, a name as `name` spells it.
    pub fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let to = match &self.to {
            To::Holds(k) => k.said(name),
            To::Element => format!("an element of {} is j", name(Name(0))),
        };
        format!("{} ==> {to} for every j", self.from.said(name))
    }
}

impl Keyed {
    /// `o` at any key, its argument at `key`.
    pub fn of(o: &Opaque, key: usize) -> Keyed {
        let mut atom = o.clone();
        atom.args[key] = Term::Side(Side::one(Operand::of(Val::Lit(Lit::Int(0)))));
        Keyed { atom, key }
    }

    /// The atom at the key `j`.
    pub fn at(&self, j: &Term) -> Opaque {
        let mut o = self.atom.clone();
        o.args[self.key] = j.clone();
        o
    }

    /// The key of `o` where `o` is the atom at a key.
    pub fn key_of<'o>(&self, o: &'o Opaque) -> Option<&'o Term> {
        let same = o.neg == self.atom.neg
            && o.head == self.atom.head
            && o.args.len() == self.atom.args.len()
            && (o.args.iter().zip(&self.atom.args).enumerate())
                .all(|(i, (a, b))| i == self.key || a == b);
        same.then(|| &o.args[self.key])
    }

    /// The atom at the key `j` in source form, a name as `name` spells it.
    fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let args: Vec<String> = (self.atom.args.iter().enumerate())
            .map(|(i, a)| match a {
                _ if i == self.key => "j".to_string(),
                Term::Side(s) => s.said(name),
                _ => "..".to_string(),
            })
            .collect();
        match &self.atom.head {
            Head::Call(f, _) if f.starts_with('@') && !args.is_empty() => {
                let f = crate::prelude::method_surface(f);
                format!("{}.{f}({})", args[0], args[1..].join(", "))
            }
            Head::Call(f, _) => format!("{f}({})", args.join(", ")),
            _ => args.join(" == "),
        }
    }

    /// The names the atom reads; `None` where an argument is no sum.
    pub fn names(&self) -> Option<Vec<Name>> {
        let mut out = Vec::new();
        for a in &self.atom.args {
            let Term::Side(s) = a else { return None };
            out.extend(s.terms().filter_map(|(_, o)| match o.of {
                Val::Name(n) => Some(n),
                Val::Lit(_) => None,
            }));
        }
        Some(out)
    }

    /// The atom with each name replaced as [`Opaque::at`] replaces it.
    pub fn map(&self, by: &dyn Fn(usize) -> Option<Operand>) -> Option<Keyed> {
        Some(Keyed {
            atom: self.atom.at(by)?,
            key: self.key,
        })
    }
}

/// An [`Opaque`] atom and its clause text, which a refusal quotes.
#[derive(Debug, Clone, PartialEq)]
pub struct Stated {
    pub atom: Opaque,
    pub says: Arc<str>,
}

impl Stated {
    /// The atom in an instance of its function: the call it makes at the type
    /// arguments `subst` gives.
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        if let Head::Call(_, ts) = &mut self.atom.head {
            for t in ts {
                *t = crate::types::substitute_bound(t, subst);
            }
        }
    }
}

impl Opaque {
    /// The atom with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Opaque> {
        self.at(&|k| Some(Operand::of(by(k)?)))
    }

    /// The atom with each name replaced as [`Side::at`] replaces it.
    pub fn at(&self, by: &dyn Fn(usize) -> Option<Operand>) -> Option<Opaque> {
        let args = (self.args.iter().map(|t| t.at(by))).collect::<Option<_>>()?;
        Some(Opaque {
            args,
            ..self.clone()
        })
    }

    /// The atom with each type argument of its call replaced by `by`'s answer.
    pub fn typed(&self, by: &dyn Fn(&crate::ast::Bound) -> crate::ast::Bound) -> Opaque {
        let head = match &self.head {
            Head::Call(n, ts) => Head::Call(n.clone(), ts.iter().map(by).collect()),
            h => h.clone(),
        };
        Opaque {
            head,
            ..self.clone()
        }
    }

    /// Whether an operand of the atom reads the name `n`.
    pub fn reads(&self, n: Name) -> bool {
        self.args.iter().any(|t| t.reads(n))
    }

    /// The atom with `!` taken off or put on.
    pub fn negated(&self) -> Opaque {
        Opaque {
            neg: !self.neg,
            ..self.clone()
        }
    }
}

impl Atom {
    /// Whether a side reads the payload of the result ([`PAYLOAD`]).
    pub fn reads_payload(&self) -> bool {
        (self.l.terms().chain(self.r.terms()))
            .any(|(_, o)| o.part.as_deref().is_some_and(|p| payload_of(p).is_some()))
    }

    /// The atom with each `Val::Name(Name(k))` of [`clauses`] replaced by
    /// `by(k)`: a call's argument or a body's parameter. `None` when `by`
    /// has none.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Atom> {
        Some(Atom {
            l: self.l.with(by)?,
            op: self.op,
            r: self.r.with(by)?,
            ty: self.ty.clone(),
        })
    }

    /// The atom in an instance of its function: an `Int<N>` at the size `subst`
    /// gives.
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        if self.ty.open_int().is_some() {
            self.ty = crate::types::substitute(&self.ty, subst);
        }
        for (_, o) in self.l.terms_mut().chain(self.r.terms_mut()) {
            if let Val::Lit(l) = &mut o.of {
                l.closed(subst);
            }
        }
    }

    /// Puts the name `by` gives in place of each const parameter an instance
    /// leaves open. `false` where a constant over one is left, which has no name.
    pub fn opened(&mut self, by: &dyn Fn(&str) -> Option<Name>) -> bool {
        (self.l.terms_mut().chain(self.r.terms_mut())).all(|(_, o)| {
            let Val::Lit(Lit::Const(n)) = &o.of else {
                return true;
            };
            let named = n.as_param().and_then(|p| by(p));
            named.map(|n| o.of = Val::Name(n)).is_some()
        })
    }

    /// Whether an operand of the atom reads the name `n`.
    pub fn reads(&self, n: Name) -> bool {
        [&self.l, &self.r]
            .iter()
            .any(|s| s.terms().any(|(_, o)| o.of == Val::Name(n)))
    }

    /// The comparison in source form, each name as `name` spells it.
    pub fn said(&self, name: &dyn Fn(Name) -> String) -> String {
        let op = crate::parser::binop_text(self.op);
        format!("{} {op} {}", self.l.said(name), self.r.said(name))
    }

    /// The comparison with each operand replaced by `by`'s answer.
    pub fn map(&self, by: &dyn Fn(&Operand) -> Option<Operand>) -> Option<Atom> {
        Some(Atom {
            l: self.l.map(by)?,
            op: self.op,
            r: self.r.map(by)?,
            ty: self.ty.clone(),
        })
    }
}

/// The comparisons the `where` clause of each parameter of `f` states, by
/// parameter index, over `Val::Name(Name(k))` for parameter `k`
/// ([`Atom::with`]). The clause holds where the call starts. It reads
/// `read` parameters, which no write reaches while the call runs, and
/// earlier `modify` ones, after whose writes the body proves it again while
/// the parameter is read later ([`Raises::Depends`]). The error is the parameter and the rule the checker
/// refuses the first bad clause with.
pub fn clauses<'f>(
    f: &'f Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<(usize, Vec<Atom>)>, (&'f crate::ast::Param, crate::rules::Rule)> {
    let mut out = Vec::new();
    for (k, p) in f.params.iter().enumerate() {
        let Some(e) = &p.clause else { continue };
        let name = crate::rules::DeclName(&f.name);
        let entry = |why: &str| (p, rule!(ClauseEntry, name, why));
        if f.is_gen || f.is_export_extern {
            return Err(entry("the host calls it by name and checks no clause"));
        }
        let fn_typed =
            |q: &crate::ast::Param| matches!(&*crate::types::resolved(&q.ty, decls), Type::Fn(..));
        if f.params.iter().any(fn_typed) {
            return Err(entry(
                "it takes a `fn` parameter, which a call binds apart from its arguments",
            ));
        }
        let mut atoms = Vec::new();
        conjuncts(Of::Param(f, k), e, decls, &mut atoms, &mut Rest::of(orders))
            .map_err(|r| (p, r))?;
        // A fact holds of the argument the call proved it of, whatever the
        // body does with it; a comparison must hold for the whole call.
        if atoms.is_empty() {
            continue;
        }
        if p.capability != Capability::Read {
            let (param, cap) = (p.name.as_str(), p.capability.word());
            return Err((p, rule!(ClauseChanges, param, name = param, cap)));
        }
        out.push((k, atoms));
    }
    Ok(out)
}

/// The comparisons the `where` clause `e` of a refined integer type states
/// of its `value`, over `Val::Name(Name(0))` ([`Atom::with`]): what a const
/// parameter of that kind assumes. The error is the rule the checker
/// refuses the clause with.
pub fn value_atoms(
    e: &Expr,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Atom>, crate::rules::Rule> {
    let of = Of::Let {
        name: "value",
        ty: &Type::Int,
        bounds: None,
        names: &[],
    };
    let mut atoms = Vec::new();
    conjuncts(of, e, decls, &mut atoms, &mut Rest::of(orders))?;
    Ok(atoms)
}

/// The comparisons the rule of the record declaration `d` states, over
/// `Val::Name(Name(0))` for the record and its fields as parts
/// ([`Atom::with`]). The error is the rule a part outside the comparisons
/// the clause of a record parameter states is refused by.
pub fn record_atoms(
    d: &TypeDecl,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Atom>, crate::rules::Rule> {
    let (Type::Record(fields), Some(e)) = (&d.base, &d.predicate) else {
        return Ok(Vec::new());
    };
    let mut e = e.clone();
    crate::project::walk_bare(&mut e, &mut |e| match e {
        Expr::Var { name, line, .. } if fields.iter().any(|f| f.name == *name) => {
            *e = Expr::field(Expr::var("value", *line), name.as_str(), *line);
        }
        _ => {}
    });
    let of = Of::Let {
        name: "value",
        ty: &d.base,
        bounds: None,
        names: &[],
    };
    let mut atoms = Vec::new();
    conjuncts(of, &e, decls, &mut atoms, &mut Rest::of(orders))?;
    Ok(atoms)
}

/// Which fact a fact clause states of a sequence: the linked name of the
/// order predicate it calls ([`crate::order::Names::pred`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Word(pub String);

impl Word {
    /// The fact a clause `e` states: a call `p<O>(value)` of an order
    /// predicate `p` at one order. Any other call of `p` is an opaque atom.
    pub(crate) fn of(e: &Expr, orders: &crate::order::Names) -> Option<(Word, Type)> {
        let Expr::Call {
            name,
            type_args,
            args,
            ..
        } = e
        else {
            return None;
        };
        match (type_args.as_slice(), args.as_slice()) {
            ([crate::ast::Arg::Type(o)], [Expr::Var { name: v, .. }])
                if v == "value" && orders.pred(name) =>
            {
                Some((Word(name.clone()), o.clone()))
            }
            _ => None,
        }
    }
}

/// A fact of a sequence under an order: the order as the declaration writes
/// it, a [`Type::Order`] or a type parameter bound by `Order`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fact {
    pub word: Word,
    pub order: Type,
}

impl Fact {
    /// The fact as the opaque atom of a call of its word on name `n`, which
    /// the prover reads as any other predicate call.
    pub fn stated(&self, n: usize) -> Stated {
        let atom = Opaque {
            neg: false,
            head: Head::Call(
                self.word.0.clone(),
                vec![crate::types::Bound::Type(self.order.clone())],
            ),
            args: vec![Term::Side(Side::one(Operand {
                of: Val::Name(Name(n as u32)),
                part: None,
            }))],
        };
        Stated {
            atom,
            says: format!("{}<{}>(value)", self.word.0, self.order).into(),
        }
    }
}

/// What a parameter's fact clause requires of the argument. Every call
/// proves it; nothing checks it at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub param: usize,
    pub fact: Fact,
}

/// A `let`'s `where` clause: a promise about the binding, and about the
/// names in scope it reads, that every write of them keeps. Its comparisons
/// are checked after each write of the binding unless proven, and proven
/// after each write of another name it reads while the binding is read
/// later; its facts are never checked at run time, and the fact judgment
/// refuses a write that may break one.
#[derive(Debug, Clone, PartialEq)]
pub struct Promise {
    /// The line of the `let` or the parameter.
    pub line: usize,
    /// The comparisons, over `Val::Name(Name(0))` for `value` and
    /// `Val::Name(Name(j))` for the name `names[j - 1]` of [`Promise::of`]
    /// ([`Atom::with`]).
    pub atoms: Vec<Atom>,
    pub facts: Vec<Fact>,
    /// The opaque atoms, over the names `atoms` reads.
    pub opaque: Vec<Stated>,
    /// The sentence a failed comparison prints ([`crate::trap::let_clause`]).
    pub says: Arc<str>,
}

impl Promise {
    /// The promise of the `let` `s`, in a body whose type parameters `bounds`
    /// bounds and whose local names in scope before `s` that the clause reads
    /// are `names`; `None` for a `let` without a clause. A `let` without a
    /// type, which a value type whose base its argument's type fixes leaves
    /// ([`crate::ctor`]), binds a value of type `typed`. The error is the
    /// line and the rule the checker refuses the clause with.
    pub fn of(
        s: &Stmt,
        typed: Option<&Type>,
        bounds: Option<&Bounds>,
        names: &[(String, Type)],
        decls: &dyn Decls,
        orders: &crate::order::Names,
    ) -> Result<Option<Promise>, (usize, crate::rules::Rule)> {
        let Stmt::Let {
            name,
            ty,
            clause: Some(e),
            line,
            ..
        } = s
        else {
            return Ok(None);
        };
        let Some(ty) = ty.as_ref().or(typed) else {
            return Ok(None);
        };
        let of = Of::Let {
            name,
            ty,
            bounds,
            names,
        };
        let (mut atoms, mut rest) = (Vec::new(), Rest::of(orders));
        conjuncts(of, e, decls, &mut atoms, &mut rest).map_err(|r| (*line, r))?;
        let facts = facts(of, e, decls, orders).map_err(|r| (*line, r))?;
        Ok(Some(Promise {
            line: *line,
            atoms,
            facts,
            opaque: rest.opaque,
            says: crate::trap::let_clause(name).into(),
        }))
    }

    /// Whether a comparison reads a name other than `binding`, the promise's
    /// own: whether a write of another name re-proves it ([`Raises::Depends`]).
    pub fn reaches(&self, binding: crate::core::Name) -> bool {
        let other = |(_, o): &(i64, Operand)| matches!(o.of, Val::Name(m) if m != binding);
        (self.atoms.iter()).any(|a| a.l.terms().chain(a.r.terms()).any(other))
    }

    /// The promise with each name replaced as [`Atom::with`] replaces it;
    /// `None` when `by` has none.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Promise> {
        let atoms = (self.atoms.iter().map(|a| a.with(by))).collect::<Option<_>>()?;
        let opaque = (self.opaque.iter())
            .map(|s| {
                Some(Stated {
                    atom: s.atom.with(by)?,
                    ..s.clone()
                })
            })
            .collect::<Option<_>>()?;
        Some(Promise {
            atoms,
            opaque,
            ..self.clone()
        })
    }
}

/// A `while` loop's invariant: comparisons that hold at the loop's head. The
/// state before the loop proves them, and so does the end of each turn; the
/// head assumes them. Nothing checks them at run time: a program whose proof
/// fails is refused ([`Raises::Invariant`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Invariant {
    /// The comparisons, over the body's names.
    pub atoms: Vec<Atom>,
    /// The opaque atoms, over the names `atoms` reads.
    pub opaque: Vec<Stated>,
    /// The comparisons that multiply values, over the same names.
    pub products: Vec<Product>,
    /// The bounded quantifiers, over the same names.
    pub bounded: Vec<Bounded>,
    /// The invariant in source form.
    pub says: Arc<str>,
    /// `decreases(m)`: the measure `m`, an `Int64` sum that is at least zero
    /// after the guard holds and falls on every turn, so the loop ends; and
    /// `m` in source form.
    pub measure: Option<(Side, Arc<str>)>,
    /// The loop's line.
    pub line: usize,
    /// The line of the body's last statement, where a turn that falls off the
    /// body ends.
    pub end: usize,
}

impl Invariant {
    /// The clause `e` of the `while` on `line`, whose body's last statement
    /// is on `end`, over `Val::Name(Name(j))` for `names[j]`, the names in
    /// scope it reads and their types ([`Atom::with`]). A `decreases(m)`
    /// conjunct is the measure, at most one. The error is the rule the
    /// checker refuses the clause with.
    pub fn of(
        e: &Expr,
        line: usize,
        end: usize,
        names: &[(String, Type)],
        proof: bool,
        decls: &dyn Decls,
        orders: &crate::order::Names,
    ) -> Result<Invariant, crate::rules::Rule> {
        let of = Of::Loop { line, names, proof };
        let mut parts = Vec::new();
        split(e, &mut parts);
        let (mut atoms, mut rest, mut measure) = (Vec::new(), Rest::of(orders), None);
        let mut says = Vec::new();
        for p in parts {
            let m = match p {
                Expr::Call { name, args, .. } if name == DECREASES => args,
                _ => {
                    conjuncts(of, p, decls, &mut atoms, &mut rest)?;
                    says.push(spelled(p));
                    continue;
                }
            };
            let [m] = m.as_slice() else {
                return Err(rule!(MeasureForm, line));
            };
            let (mut terms, mut ty) = (None, None);
            side(of, m, 1, decls, &mut terms, &mut ty)?;
            let (Some(terms), None | Some(Type::Int)) = (terms, ty) else {
                return Err(rule!(MeasureForm, line));
            };
            if measure.is_some() {
                return Err(rule!(MeasureForm, line));
            }
            measure = Some((terms, spelled(m).into()));
        }
        if !rest.facts.is_empty() {
            return Err(of.form());
        }
        Ok(Invariant {
            atoms,
            opaque: rest.opaque,
            products: rest.products,
            bounded: rest.bounded,
            says: says.join(" && ").into(),
            measure,
            line,
            end,
        })
    }

    /// The invariant with each name replaced as [`Atom::with`] replaces it.
    pub fn with(&self, by: &dyn Fn(usize) -> Option<Val>) -> Option<Invariant> {
        let measure = match &self.measure {
            Some((m, says)) => Some((m.with(by)?, says.clone())),
            None => None,
        };
        Some(Invariant {
            atoms: self
                .atoms
                .iter()
                .map(|a| a.with(by))
                .collect::<Option<_>>()?,
            opaque: (self.opaque.iter())
                .map(|o| {
                    let atom = o.atom.with(by)?;
                    Some(Stated { atom, ..o.clone() })
                })
                .collect::<Option<_>>()?,
            products: (self.products.iter())
                .map(|p| p.with(by))
                .collect::<Option<_>>()?,
            bounded: (self.bounded.iter())
                .map(|q| q.with(by))
                .collect::<Option<_>>()?,
            measure,
            ..self.clone()
        })
    }

    /// `m >= 0` for the measure `m`, the comparison its proof rows carry.
    pub fn nonnegative(&self) -> Option<Atom> {
        let (m, _) = self.measure.as_ref()?;
        let zero = Operand {
            of: Val::Lit(Lit::Int(0)),
            part: None,
        };
        Some(Atom {
            l: m.clone(),
            op: BinOp::GtEq,
            r: Side::one(zero),
            ty: Type::Int,
        })
    }
}

/// Appends to `out` the `&&` operands of `e`, each no `&&` itself.
pub(crate) fn split<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    match e {
        Expr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
            ..
        } => {
            split(lhs, out);
            split(rhs, out);
        }
        _ => out.push(e),
    }
}

/// `e` in source form, for the operators of a clause.
pub fn spelled(e: &Expr) -> String {
    let rank = |e: &Expr| match e {
        Expr::Binary { op, .. } => match op {
            BinOp::Or => 1,
            BinOp::And => 2,
            BinOp::Add | BinOp::Sub => 4,
            BinOp::Mul | BinOp::Div | BinOp::Rem => 5,
            _ => 3,
        },
        Expr::Forall { .. } => 0,
        _ => 6,
    };
    match e {
        Expr::Var { name, .. } => name.clone(),
        Expr::Field { expr, field, .. } => format!("{}.{field}", spelled(expr)),
        Expr::Int(n, _) => n.to_string(),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } if rank(expr) == 6 => format!("-{}", spelled(expr)),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => format!("-({})", spelled(expr)),
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } if rank(expr) == 6 => format!("!{}", spelled(expr)),
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => format!("!({})", spelled(expr)),
        Expr::Call { name, args, .. } if name == AT && args.len() == 2 => {
            format!("{}[{}]", spelled(&args[0]), spelled(&args[1]))
        }
        Expr::Call { name, args, .. } if name == PAYLOAD => match args.as_slice() {
            [_, _, Expr::Int(i, _), Expr::Int(n, _)] => payload_name(*i, *n),
            _ => "y".to_string(),
        },
        Expr::Call { name, args, .. }
            if crate::prelude::method_surface(name) != name && !args.is_empty() =>
        {
            let rest: Vec<String> = args[1..].iter().map(spelled).collect();
            let method = crate::prelude::method_surface(name);
            format!("{}.{method}({})", spelled(&args[0]), rest.join(", "))
        }
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } => {
            let name = written(name);
            let args: Vec<String> = args.iter().map(spelled).collect();
            let tys: Vec<String> = type_args.iter().map(|t| t.to_string()).collect();
            match tys.is_empty() {
                true => format!("{name}({})", args.join(", ")),
                false => format!("{name}<{}>({})", tys.join(", "), args.join(", ")),
            }
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let at = rank(e);
            let wrap = |x: &Expr, tight: bool| match rank(x) < at || (tight && rank(x) == at) {
                true => format!("({})", spelled(x)),
                false => spelled(x),
            };
            // `p ==> q ==> r` is `p ==> (q ==> r)`, so a premise that is an
            // implication keeps its parentheses.
            let premise = *op == BinOp::Implies;
            let implies = |e: &Expr| {
                matches!(
                    e,
                    Expr::Binary {
                        op: BinOp::Implies,
                        ..
                    }
                )
            };
            let op = crate::parser::binop_text(*op);
            format!(
                "{} {op} {}",
                wrap(lhs, premise && implies(lhs)),
                wrap(rhs, true)
            )
        }
        Expr::Forall { var, ty, body, .. } => format!("forall {var}: {ty}, {}", spelled(body)),
        Expr::Bounded {
            any,
            var,
            lo,
            hi,
            body,
            ..
        } => {
            let word = if *any { "any" } else { "all" };
            let (lo, hi, body) = (spelled(lo), spelled(hi), spelled(body));
            format!("{word}({var} in {lo}..{hi}, {body})")
        }
        _ => "..".into(),
    }
}

/// What a result's fact clause guarantees of the result. The body
/// establishes it at every return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guarantee(pub Fact);

/// The facts the parameters' clauses of `f` require, in parameter order.
/// The error is the line and the rule the checker refuses the first bad
/// fact with.
pub fn requirements(
    f: &Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Requirement>, (usize, crate::rules::Rule)> {
    let mut out = Vec::new();
    for (k, p) in f.params.iter().enumerate() {
        let Some(e) = &p.clause else { continue };
        for fact in facts(Of::Param(f, k), e, decls, orders).map_err(|r| (p.line, r))? {
            out.push(Requirement { param: k, fact });
        }
    }
    Ok(out)
}

/// The facts the result clause of `f` guarantees. The error is as
/// [`requirements`]'s.
pub fn guarantees(
    f: &Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Guarantee>, (usize, crate::rules::Rule)> {
    let Some(e) = &f.ret_clause else {
        return Ok(Vec::new());
    };
    let line = e.line().max(f.line);
    let facts = facts(Of::Result(f), e, decls, orders).map_err(|r| (line, r))?;
    Ok(facts.into_iter().map(Guarantee).collect())
}

/// The frames the result clause of `f` states ([`Frame`]). The error is as
/// [`requirements`]'s.
pub fn frames(
    f: &Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Frame>, (usize, crate::rules::Rule)> {
    let Some(e) = f.ret_clause.as_ref().filter(|e| forall_in(e)) else {
        return Ok(Vec::new());
    };
    let line = e.line().max(f.line);
    let mut rest = Rest::of(orders);
    conjuncts(Of::Result(f), e, decls, &mut Vec::new(), &mut rest).map_err(|r| (line, r))?;
    Ok(rest.frames)
}

/// The [`Carry`]s the result clause of `f` states; none where the checker
/// refuses it.
pub fn carries(f: &Function, decls: &dyn Decls, orders: &crate::order::Names) -> Vec<Carry> {
    let Some(e) = f.ret_clause.as_ref().filter(|e| forall_in(e)) else {
        return Vec::new();
    };
    let mut rest = Rest::of(orders);
    match conjuncts(Of::Result(f), e, decls, &mut Vec::new(), &mut rest) {
        Ok(()) => rest.carries,
        Err(_) => Vec::new(),
    }
}

/// The [`Carry`] `forall var: _, body` of the result clause of `f` states;
/// `None` where `body` has another form.
fn carry(
    of: Of,
    f: &Function,
    var: &str,
    body: &Expr,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Option<Carry> {
    let Expr::Binary {
        op: BinOp::Implies,
        lhs,
        rhs,
        ..
    } = body
    else {
        return None;
    };
    let keyed = |e: &Expr| {
        let Expr::Call { args, .. } = e else {
            return None;
        };
        let is_var = |a: &Expr| matches!(a, Expr::Var { name, .. } if name == var);
        let mut at = args.iter().enumerate().filter(|(_, a)| is_var(a));
        let (key, _) = at.next()?;
        if args
            .iter()
            .enumerate()
            .any(|(i, a)| i != key && mentions(a, var))
        {
            return None;
        }
        // Any name the clause may read stands for the key until `Keyed::of`
        // takes it out.
        let named = args
            .iter()
            .find(|a| !is_var(a) && matches!(a, Expr::Var { .. }))?;
        let mut call = e.clone();
        if let Expr::Call { args, .. } = &mut call {
            args[key] = named.clone();
        }
        let atom = opaque(of, &call, false, decls, orders).ok()??;
        Some(Keyed::of(&atom, key))
    };
    let result = Name(0);
    // `from` holds before the call, so it reads no parameter the call writes.
    let before = |n: &Name| {
        let p = n.index().checked_sub(1).and_then(|i| f.params.get(i));
        p.is_some_and(|p| p.capability != Capability::Modify)
    };
    let from = keyed(lhs).filter(|k| k.names().is_some_and(|ns| ns.iter().all(before)))?;
    let to = match &**rhs {
        Expr::Bounded { .. } => element_of(rhs, var).then_some(To::Element)?,
        e => To::Holds(keyed(e).filter(|k| k.atom.reads(result))?),
    };
    Some(Carry {
        from,
        to,
        says: spelled(body).into(),
    })
}

/// Whether `e` is `any(i in 0..value.length, value[i] == j)`, either way
/// round, for the bound name `j`.
fn element_of(e: &Expr, j: &str) -> bool {
    let named = |e: &Expr, n: &str| matches!(e, Expr::Var { name, .. } if name == n);
    let Expr::Bounded {
        any: true,
        var,
        lo,
        hi,
        body,
        ..
    } = e
    else {
        return false;
    };
    let Expr::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
        ..
    } = &**body
    else {
        return false;
    };
    let at = |e: &Expr| {
        matches!(e, Expr::Call { name, args, .. } if name == AT
            && matches!(&args[..], [xs, i] if named(xs, "value") && named(i, var)))
    };
    let length = spelled(hi) == "value.length";
    var != j
        && matches!(&**lo, Expr::Int(0, _))
        && length
        && ((at(lhs) && named(rhs, j)) || (named(lhs, j) && at(rhs)))
}

/// Whether a conjunct of `e` is a `forall`.
fn forall_in(e: &Expr) -> bool {
    match e {
        Expr::Forall { .. } => true,
        Expr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
            ..
        } => forall_in(lhs) || forall_in(rhs),
        _ => false,
    }
}

/// The [`Frame`] `forall var: _, body` of the result clause of `f` states,
/// `None` where `body` has another form.
fn frame(
    of: Of,
    f: &Function,
    var: &str,
    body: &Expr,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Option<Frame> {
    fn named(e: &Expr) -> Option<&str> {
        match e {
            Expr::Var { name, .. } => Some(name.as_str()),
            _ => None,
        }
    }
    // `j != k ==> f(s, j) == f(old(s), j)`, or `f(s, j) == f(old(s), j)`
    // for every key.
    let (k, now, was) = match body {
        Expr::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
            ..
        } => {
            let (
                Expr::Binary {
                    op: BinOp::NotEq,
                    lhs: a,
                    rhs: b,
                    ..
                },
                Expr::Binary {
                    op: BinOp::Eq,
                    lhs: now,
                    rhs: was,
                    ..
                },
            ) = (&**lhs, &**rhs)
            else {
                return None;
            };
            let k = match (named(a)?, named(b)?) {
                (j, k) | (k, j) if j == var && k != var => k,
                _ => return None,
            };
            (Some(k), now, was)
        }
        Expr::Binary {
            op: BinOp::Eq,
            lhs: now,
            rhs: was,
            ..
        } => (None, now, was),
        _ => return None,
    };
    let (
        Expr::Call {
            name,
            args: now_args,
            ..
        },
        Expr::Call {
            name: was_name,
            args: was_args,
            ..
        },
    ) = (&**now, &**was)
    else {
        return None;
    };
    if name != was_name || now_args.len() != was_args.len() {
        return None;
    }
    // `f(s, j)` against `f(old(s), j)`: one argument is a `modify`
    // parameter under `old`, and every other is spelled the same.
    let mut state = None;
    let mut key = None;
    for (i, (n, w)) in now_args.iter().zip(was_args).enumerate() {
        match (named(n), w) {
            (Some(s), Expr::Call { name, args, .. })
                if name == OLD && matches!(&args[..], [x] if named(x) == Some(s)) =>
            {
                state = state.xor(Some(s));
            }
            (Some(j), _) if j == var && named(w) == Some(var) => key = key.xor(Some(i)),
            _ if spelled(n) != spelled(w) || mentions(n, var) => return None,
            _ => {}
        }
    }
    let modifies =
        |s: &str| (f.params.iter()).any(|p| p.name == s && p.capability == Capability::Modify);
    let (key, state) = (key?, state?);
    let k_param = k.is_none_or(|k| f.params.iter().any(|p| p.name == k));
    if !modifies(state) || !k_param {
        return None;
    }
    let mut at_k = (**now).clone();
    let at = k.unwrap_or(state);
    crate::project::walk_bare(&mut at_k, &mut |e| match e {
        Expr::Var { name, .. } if name == var => *name = at.to_string(),
        _ => {}
    });
    let atom = opaque(of, &at_k, false, decls, orders).ok()??;
    Some(Frame {
        atom,
        key,
        every: k.is_none(),
    })
}

/// Whether `e` reads the name `n`.
fn mentions(e: &Expr, n: &str) -> bool {
    let mut found = false;
    crate::ast::each_expr_in(e, &mut |x| {
        found |= matches!(x, Expr::Var { name, .. } if name == n);
        !found
    });
    found
}

/// The opaque atoms the clauses of `f` state: of parameter `k`'s, as
/// `Some(k)` over [`clauses`]' names, and of the result's, as `None` over
/// [`Ensures`]' names. The error is as [`requirements`]'s.
pub fn opaques(
    f: &Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<(Option<usize>, Stated)>, (usize, crate::rules::Rule)> {
    let mut out = Vec::new();
    let params = f.params.iter().enumerate();
    let each = (params.filter_map(|(k, p)| Some((Of::Param(f, k), p.clause.as_ref()?, p.line))))
        .chain((f.ret_clause.as_ref()).map(|e| (Of::Result(f), e, e.line().max(f.line))));
    for (of, e, line) in each {
        if !opaque_in(e, orders) {
            continue;
        }
        let mut rest = Rest::of(orders);
        conjuncts(of, e, decls, &mut Vec::new(), &mut rest).map_err(|r| (line, r))?;
        let k = match of {
            Of::Param(_, k) => Some(k),
            _ => None,
        };
        out.extend(rest.opaque.into_iter().map(|o| (k, o)));
    }
    Ok(out)
}

/// The implications the result clause of `f` states ([`Implied`]). The
/// error is as [`requirements`]'s.
pub fn implications(
    f: &Function,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Implied>, (usize, crate::rules::Rule)> {
    let Some(e) = f.ret_clause.as_ref().filter(|e| opaque_in(e, orders)) else {
        return Ok(Vec::new());
    };
    let line = e.line().max(f.line);
    let mut rest = Rest::of(orders);
    conjuncts(Of::Result(f), e, decls, &mut Vec::new(), &mut rest).map_err(|r| (line, r))?;
    Ok(rest.implied)
}

/// What the result clause of a call states about arrays: the shapes the
/// fact judgment reads by the laws an order predicate states
/// (`vyrn_lower::laws`), and a builtin's shape map
/// ([`crate::prelude::ShapeMap`]). Indices are the call's parameters. Each
/// is read by the shape of the clause alone: `same(xs, ys)` below spells
/// `all(k in 0..ys.length, xs[k] == ys[k])`, and `xs[from..] == ys` spells
/// `all(k in 0..ys.length, xs[from + k] == ys[k])`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// The result is parameter `from` followed by parameter `elem`:
    /// `same(value, xs) && value[xs.length] == v`.
    Extend { from: usize, elem: usize },
    /// The `modify` parameter `arr` loses its last element, which the variant
    /// with a value holds: under `value == C(y)`, `arr.length ==
    /// old(arr.length) - 1`, `same(arr, old(arr))` and `y ==
    /// old(arr)[arr.length]`; under `value == N` of a variant without one,
    /// `arr.length == 0`.
    Truncate { arr: usize },
    /// The result is parameter `from`, element for element:
    /// `value.length == xs.length && same(value, xs)`.
    Copy { from: usize },
    /// The result is parameter `from`, of any type: `value == x`. The
    /// fact judgment reads it as a substitution, so what holds of `x` holds
    /// of the result.
    Same { from: usize },
    /// The result is empty: `value.length == 0`.
    Empty,
    /// The result is parameter `from` followed by the elements of parameter
    /// `rest`: `same(value, xs) && value[xs.length..] == ys`.
    Append { from: usize, rest: usize },
    /// The `modify` parameter `arr` has the element at parameter `at`
    /// replaced by parameter `elem`: `xs[i] == v && all(k in 0..xs.length, k
    /// != i ==> xs[k] == old(xs)[k])`.
    Write { arr: usize, at: usize, elem: usize },
    /// The `modify` parameter `arr` loses its last element, which moves into
    /// the slot parameter `at` names: `all(k in 0..xs.length, k != i ==>
    /// xs[k] == old(xs)[k]) && (i < xs.length ==> xs[i] ==
    /// old(xs)[xs.length])`.
    SwapOut { arr: usize, at: usize },
}

impl Flow {
    /// The opaque atoms the flow states whatever the call answers, over
    /// [`Ensures`]' names for a call of `params` parameters. [`Flow::Truncate`]
    /// states its atoms under a variant, [`Flow::Empty`] an integer
    /// comparison, and [`Flow::SwapOut`] its moved element under a
    /// comparison ([`Flow::implied`]), so none of those states one here.
    pub fn atoms(self, params: usize) -> Vec<Opaque> {
        let old = |k: usize| 1 + params + k;
        let starts = |k: usize| same_window(0, None, k + 1);
        match self {
            Flow::Copy { from } => vec![starts(from)],
            Flow::Same { from } => vec![eq(Term::Side(one(0)), Term::Side(one(from + 1)))],
            Flow::Extend { from, elem } => vec![
                starts(from),
                eq(
                    Term::At(named(0, None), length(from + 1)),
                    Term::Side(one(elem + 1)),
                ),
            ],
            Flow::Append { from, rest } => vec![
                starts(from),
                same_window(0, Some(length(from + 1)), rest + 1),
            ],
            Flow::Write { arr, at, elem } => vec![
                eq(
                    Term::At(named(arr + 1, None), one(at + 1)),
                    Term::Side(one(elem + 1)),
                ),
                kept(arr + 1, old(arr), at + 1),
            ],
            Flow::SwapOut { arr, at } => vec![kept(arr + 1, old(arr), at + 1)],
            Flow::Truncate { .. } | Flow::Empty => Vec::new(),
        }
    }

    /// The implication the flow states besides its atoms: the moved element
    /// of [`Flow::SwapOut`], `i < xs.length ==> xs[i] == old(xs)[xs.length]`.
    fn implied(self, params: usize) -> Option<(Opaque, Opaque)> {
        let Flow::SwapOut { arr, at } = self else {
            return None;
        };
        let (x, old) = (arr + 1, 1 + params + arr);
        let within = Opaque {
            neg: false,
            head: Head::Compare(BinOp::Lt),
            args: vec![Term::Side(one(at + 1)), Term::Side(length(x))],
        };
        let moved = eq(
            Term::At(named(x, None), one(at + 1)),
            Term::At(named(old, None), length(x)),
        );
        Some((within, moved))
    }
}

/// `all(k in 0..len, k != skip ==> xs[from + k] == ys[k])`, where `xs` is
/// name `x` and `ys` name `y`; without `k != skip ==>` where no `skip` is
/// given.
fn windows(x: usize, from: Option<Side>, y: usize, len: Side, skip: Option<Side>) -> Opaque {
    let window = |j: usize, from: Option<Side>| Term::Window {
        arr: named(j, None),
        from,
        len: len.clone(),
        skip: skip.clone(),
    };
    eq(window(x, from), window(y, None))
}

/// `all(k in 0..ys.length, xs[from + k] == ys[k])`, where `xs` is name `x`
/// and `ys` name `y`.
fn same_window(x: usize, from: Option<Side>, y: usize) -> Opaque {
    windows(x, from, y, length(y), None)
}

/// `all(k in 0..xs.length, k != i ==> xs[k] == old(xs)[k])`, where `xs` is
/// name `x`, `old(xs)` name `old` and `i` name `i`.
fn kept(x: usize, old: usize, i: usize) -> Opaque {
    windows(x, None, old, length(x), Some(one(i)))
}

/// The operand of [`Ensures`]' name `j`, or of its `part`.
fn named(j: usize, part: Option<&str>) -> Operand {
    Operand {
        of: Val::Name(Name(j as u32)),
        part: part.map(str::to_string),
    }
}

/// The side that is name `j` alone.
fn one(j: usize) -> Side {
    Side::one(named(j, None))
}

/// The side that is the length of name `j`.
fn length(j: usize) -> Side {
    Side::one(named(j, Some(crate::prelude::LENGTH)))
}

/// `l == r` as an opaque atom.
fn eq(l: Term, r: Term) -> Opaque {
    Opaque {
        neg: false,
        head: Head::Compare(BinOp::Eq),
        args: vec![l, r],
    }
}

/// The [`Flow`]s the result clause of `f` states, each where every atom of
/// its shape is a conjunct, in either order of its sides.
pub fn flows(f: &Function, decls: &dyn Decls, orders: &crate::order::Names) -> Vec<Flow> {
    let params = f.params.len();
    let opaque: Vec<Opaque> = (opaques(f, decls, orders).unwrap_or_default().into_iter())
        .filter(|(k, _)| k.is_none())
        .map(|(_, s)| s.atom)
        .collect();
    let implied = implications(f, decls, orders).unwrap_or_default();
    let ensures = Ensures::of(f, decls, orders, &f.name).ok().flatten();
    let all = |_: usize| true;
    let on = |held: bool| -> Vec<Opaque> {
        let when = |i: &&Implied| Implied::variant(&i.when).map(|(_, n)| n == 1) == Some(held);
        let then = implied.iter().filter(when).flat_map(|i| &i.then);
        then.map(|s| s.atom.clone()).collect()
    };
    let (some, none) = (on(true), on(false));
    let guarded = |(when, then): (Opaque, Opaque)| {
        let atom = |ss: &[Stated], o: &Opaque| matches!(ss, [s] if s.atom == *o);
        implied
            .iter()
            .any(|i| atom(&i.when, &when) && atom(&i.then, &then))
    };
    let holds = |atoms: &[Opaque], o: &Opaque| {
        let flipped = Opaque {
            args: o.args.iter().rev().cloned().collect(),
            ..o.clone()
        };
        atoms.contains(o) || atoms.contains(&flipped)
    };
    let mut out = Vec::new();
    let exact = Some((0, Some(0)));
    let span = |p: usize, q: Option<usize>| {
        let e = ensures.as_ref()?;
        let length = Some(crate::prelude::LENGTH);
        e.span(p, q, length, length, &all)
    };
    if span(0, None) == exact {
        out.push(Flow::Empty);
    }
    for (k, p) in f.params.iter().enumerate() {
        let mut shapes = Vec::new();
        if span(0, Some(k + 1)) == exact {
            shapes.push(Flow::Copy { from: k });
        }
        shapes.push(Flow::Same { from: k });
        for j in (0..params).filter(|j| *j != k) {
            shapes.push(Flow::Extend { from: k, elem: j });
            shapes.push(Flow::Append { from: k, rest: j });
        }
        if p.capability == Capability::Modify {
            for i in (0..params).filter(|i| *i != k) {
                shapes.push(Flow::SwapOut { arr: k, at: i });
                for j in (0..params).filter(|j| *j != k && *j != i) {
                    shapes.push(Flow::Write {
                        arr: k,
                        at: i,
                        elem: j,
                    });
                }
            }
        }
        let stated = |s: &Flow| {
            s.atoms(params).iter().all(|o| holds(&opaque, o))
                && s.implied(params).is_none_or(guarded)
        };
        out.extend(shapes.into_iter().filter(stated));
        if p.capability != Capability::Modify {
            continue;
        }
        let (x, old) = (k + 1, 1 + params + k);
        let mut shrunk = length(old);
        shrunk.rest.push((
            -1,
            Operand {
                of: Val::Lit(Lit::Int(1)),
                part: None,
            },
        ));
        let truncate = [
            eq(Term::Side(length(x)), Term::Side(shrunk)),
            windows(x, None, old, length(x), None),
            eq(
                Term::Payload(named(0, None), 0),
                Term::At(named(old, None), length(x)),
            ),
        ];
        let zero = Side::one(Operand {
            of: Val::Lit(Lit::Int(0)),
            part: None,
        });
        let emptied = eq(Term::Side(length(x)), Term::Side(zero));
        if truncate.iter().all(|o| holds(&some, o)) && holds(&none, &emptied) {
            out.push(Flow::Truncate { arr: k });
        }
    }
    out
}

/// Whether the clause `e` may state an opaque atom or an implication: some
/// part of it is an atom ([`is_opaque`]), where `orders` names the fact
/// words, or a `==>`, whose sides may only compare integers. Allocates
/// nothing.
pub fn opaque_in(e: &Expr, orders: &crate::order::Names) -> bool {
    let mut found = false;
    crate::ast::each_expr_in(e, &mut |x| {
        found |= is_opaque(x, orders) || names_eq(x) || implies(x);
        !found
    });
    found
}

/// Whether `e` is `p ==> q`.
fn implies(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Binary {
            op: BinOp::Implies,
            ..
        }
    )
}

/// Whether `e` is `l == r` of two names, either under `old(..)`: an opaque
/// atom where neither is an integer or an array ([`same`]).
fn names_eq(e: &Expr) -> bool {
    let name = |e: &Expr| match e {
        Expr::Var { .. } => true,
        Expr::Call { name, args, .. } => name == OLD && matches!(args[..], [Expr::Var { .. }]),
        _ => false,
    };
    matches!(e, Expr::Binary { op: BinOp::Eq, lhs, rhs, .. } if name(lhs) && name(rhs))
}

/// `e`, a result clause of `of` or a part of one, as an opaque equality
/// where it is `l == r` of two names neither of which is an integer or an
/// array ([`Flow::Same`]); `None` for any other clause, or one under `neg`.
fn same(of: Of, e: &Expr, neg: bool, decls: &dyn Decls) -> Option<Opaque> {
    let (Of::Result(_), Expr::Binary { lhs, rhs, .. }, true, false) = (of, e, names_eq(e), neg)
    else {
        return None;
    };
    let whole = |x: &Expr| {
        let (name, old) = match x {
            Expr::Var { name, .. } => (name, false),
            Expr::Call { args, .. } => match &args[..] {
                [Expr::Var { name, .. }] => (name, true),
                _ => return None,
            },
            _ => return None,
        };
        let (j, ty) = sibling(of, name, old).ok()?;
        let t = crate::types::resolve(ty, decls);
        let scalar = t.is_integral() || t.is_seq();
        (!scalar).then(|| Term::Side(one(j)))
    };
    Some(eq(whole(lhs)?, whole(rhs)?))
}

/// The facts the clause `e` of `of` states, each of an array of its order's
/// element type.
fn facts(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Vec<Fact>, crate::rules::Rule> {
    let mut rest = Rest::of(orders);
    conjuncts(of, e, decls, &mut Vec::new(), &mut rest)?;
    let subject = of.subject();
    let bound = orders.name(crate::order::Known::Order);
    let resolve = |t: &Type| crate::types::resolve(t, decls);
    (rest.facts.into_iter())
        .map(|(word, order)| {
            let elem = match &order {
                Type::Order(o) => Some(o.elem().clone()),
                Type::Param(p) => (of.bounds().and_then(|bs| bs.get(p)).into_iter())
                    .flatten()
                    .any(|b| Some(b.protocol.as_str()) == bound)
                    .then(|| Type::Elem(Box::new(order.clone()))),
                _ => None,
            };
            let elem = elem.ok_or_else(|| {
                rule!(
                    FactOrder,
                    word = crate::rules::DeclName(&word.0),
                    ty = order.clone()
                )
            })?;
            match resolve(subject) {
                t if t.array_of().is_some_and(|e| resolve(e) == resolve(&elem)) => {
                    Ok(Fact { word, order })
                }
                ty => Err(rule!(
                    FactSubject,
                    word = crate::rules::DeclName(&word.0),
                    ty,
                    order = order.clone(),
                    elem
                )),
            }
        })
        .collect()
}

impl Ensures {
    /// The result clause of `f`, `None` without one. `func` is `f`'s name as
    /// a failure prints it. A parameter the clause names is its value at the
    /// return, which is the argument's after the call; `old(e)` is `e` where
    /// the call starts. The error is the line and the rule the checker
    /// refuses the clause with.
    pub fn of(
        f: &Function,
        decls: &dyn Decls,
        orders: &crate::order::Names,
        func: &str,
    ) -> Result<Option<Ensures>, (usize, crate::rules::Rule)> {
        let Some(e) = &f.ret_clause else {
            return Ok(None);
        };
        let line = e.line().max(f.line);
        let of = Of::Result(f);
        let (mut atoms, mut or) = (Vec::new(), Vec::new());
        let facts = &mut Rest::of(orders);
        match joins(of, e, false) {
            true => or = cases(of, e, false, decls, facts).map_err(|r| (line, r))?,
            false => conj(of, e, false, decls, &mut atoms, facts).map_err(|r| (line, r))?,
        }
        // A fact is only a conjunct, so no case of `or` is empty.
        let products = std::mem::take(&mut facts.products);
        let payload = std::mem::take(&mut facts.payload);
        let guarded = std::mem::take(&mut facts.guarded);
        let empty = atoms.is_empty() && or.is_empty() && products.is_empty();
        if empty && payload.is_empty() && guarded.is_empty() {
            return Ok(None);
        }
        let says = crate::trap::result_clause(func).into();
        let params = f.params.len();
        let clause = (!payload.is_empty()).then(|| spelled_clause(e).into());
        Ok(Some(Ensures {
            atoms,
            or,
            products,
            payload,
            guarded,
            clause,
            params,
            says,
            line,
        }))
    }

    /// The clause in an instance of its function ([`Atom::instance`]).
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        let guarded =
            (self.guarded.iter_mut()).flat_map(|(when, then)| when.iter_mut().chain(then));
        (self.atoms.iter_mut())
            .chain(self.or.iter_mut().flatten())
            .chain(&mut self.payload)
            .chain(guarded)
            .for_each(|a| a.instance(subst));
    }

    /// The bounded quantifiers of `f`'s result clause, numbered as its
    /// comparisons are; empty where it states none or the checker refuses
    /// it.
    pub fn bounded(f: &Function, decls: &dyn Decls, orders: &crate::order::Names) -> Vec<Bounded> {
        let Some(e) = &f.ret_clause else {
            return Vec::new();
        };
        let mut any = false;
        crate::ast::each_expr_in(e, &mut |x| {
            any |= matches!(x, Expr::Bounded { .. });
            !any
        });
        let rest = &mut Rest::of(orders);
        match any && conjuncts(Of::Result(f), e, decls, &mut Vec::new(), rest).is_ok() {
            true => std::mem::take(&mut rest.bounded),
            false => Vec::new(),
        }
    }

    /// Whether a return checks a comparison or a product, besides the
    /// payload's.
    pub fn checks(&self) -> bool {
        !(self.atoms.is_empty() && self.or.is_empty() && self.products.is_empty())
    }

    /// Whether the clause compares the payload of the result: each return
    /// states a proof row ([`Raises::Payload`]).
    pub fn states_payload(&self) -> bool {
        !self.payload.is_empty()
    }

    /// How many cases the clause states: one without `||`.
    pub fn cases(&self) -> usize {
        self.or.len().max(1)
    }

    /// The comparisons of case `case`, over the clause's own names: 0 for the
    /// result, `k + 1` for parameter `k`, and past them `old(..)` of each.
    pub fn case(&self, case: usize) -> &[Atom] {
        match self.or.is_empty() {
            true => &self.atoms,
            false => &self.or[case],
        }
    }

    /// The comparisons of case `case` over `result`, the value a return
    /// hands back or the name a call binds, `param(k)`, the value of
    /// parameter `k` after the call, and `old(k, part)`, the value of
    /// `old(..)` of parameter `k`'s `part`, which replaces the whole operand.
    /// `None` for a comparison with a side that has no value.
    pub fn over<'a>(
        &'a self,
        case: usize,
        result: Option<&'a Val>,
        param: &'a dyn Fn(usize) -> Option<Val>,
        old: &'a dyn Fn(usize, Option<&str>) -> Option<Val>,
    ) -> impl Iterator<Item = Option<Atom>> + 'a {
        let by = self.operands(result, param, old);
        self.case(case).iter().map(move |a| a.map(&by))
    }

    /// The implications between comparisons, over the names of
    /// [`Ensures::over`]: the premises, then what holds under them. One with
    /// a premise that reads a side of no value is left out, and so is such a
    /// conclusion.
    pub fn guarded_over<'a>(
        &'a self,
        result: Option<&'a Val>,
        param: &'a dyn Fn(usize) -> Option<Val>,
        old: &'a dyn Fn(usize, Option<&str>) -> Option<Val>,
    ) -> impl Iterator<Item = (Vec<Atom>, Vec<Atom>)> + 'a {
        let by = self.operands(result, param, old);
        self.guarded.iter().filter_map(move |(when, then)| {
            let when = when.iter().map(|a| a.map(&by)).collect::<Option<_>>()?;
            Some((when, then.iter().filter_map(|a| a.map(&by)).collect()))
        })
    }

    /// The comparisons that multiply values, over the names of
    /// [`Ensures::over`].
    pub fn products_over<'a>(
        &'a self,
        result: Option<&'a Val>,
        param: &'a dyn Fn(usize) -> Option<Val>,
        old: &'a dyn Fn(usize, Option<&str>) -> Option<Val>,
    ) -> impl Iterator<Item = Option<Product>> + 'a {
        let by = self.operands(result, param, old);
        self.products.iter().map(move |p| p.map(&by))
    }

    /// The comparisons over the payload of the result, over the names of
    /// [`Ensures::over`]: each reads the payload of `result`.
    pub fn payload_over<'a>(
        &'a self,
        result: Option<&'a Val>,
        param: &'a dyn Fn(usize) -> Option<Val>,
        old: &'a dyn Fn(usize, Option<&str>) -> Option<Val>,
    ) -> impl Iterator<Item = Option<Atom>> + 'a {
        let by = self.operands(result, param, old);
        self.payload.iter().map(move |a| a.map(&by))
    }

    /// Comparison `i` of a clause of one case in source form, its products
    /// after its other comparisons and parameter `k` as `param(k)` spells it.
    pub fn conjunct(&self, i: usize, param: &dyn Fn(usize) -> String) -> Option<String> {
        let name = |n: Name| match n.index().checked_sub(1) {
            None => "value".to_string(),
            Some(k) if k < self.params => param(k),
            Some(k) => format!("old({})", param(k - self.params)),
        };
        if !self.or.is_empty() {
            return None;
        }
        match self.atoms.get(i) {
            Some(a) => Some(a.said(&name)),
            None => (self.products.get(i - self.atoms.len())).map(|p| p.said(&name)),
        }
    }

    /// Each operand of the clause over the names of [`Ensures::over`].
    fn operands<'a>(
        &'a self,
        result: Option<&'a Val>,
        param: &'a dyn Fn(usize) -> Option<Val>,
        old: &'a dyn Fn(usize, Option<&str>) -> Option<Val>,
    ) -> impl Fn(&Operand) -> Option<Operand> + 'a {
        move |o: &Operand| {
            let Val::Name(j) = &o.of else {
                return Some(o.clone());
            };
            let of = match j.index().checked_sub(1) {
                None => result.cloned()?,
                Some(k) if k < self.params => param(k)?,
                Some(k) => {
                    let of = old(k - self.params, o.part.as_deref())?;
                    return Some(Operand { of, part: None });
                }
            };
            Some(Operand {
                of,
                part: o.part.clone(),
            })
        }
    }

    /// The bounds `lo` and `hi` of `p - old(p)`, where `p` is the `part` of
    /// the `modify` parameter `k`, over the cases `live` keeps ([`Ensures::span`]).
    pub fn moves(
        &self,
        k: usize,
        part: Option<&str>,
        live: &dyn Fn(usize) -> bool,
    ) -> Option<(i64, Option<i64>)> {
        self.span(k + 1, Some(1 + self.params + k), part, part, live)
    }

    /// The bounds `lo` and `hi` of `r - p`, where `r` is the `part` of the
    /// result and `p` the `of` of parameter `k`, over the cases `live` keeps.
    pub fn grows(
        &self,
        k: usize,
        part: Option<&str>,
        of: Option<&str>,
        live: &dyn Fn(usize) -> bool,
    ) -> Option<(i64, Option<i64>)> {
        self.span(0, Some(k + 1), part, of, live)
    }

    /// The bounds case `case` states on `old(..)` of the `part` of the
    /// `modify` parameter `k` alone: a value outside them refutes the case.
    pub fn needs(&self, case: usize, k: usize, part: Option<&str>) -> (Option<i64>, Option<i64>) {
        self.bounds(case, 1 + self.params + k, None, part, part)
    }

    /// The bounds of `p - q` over the cases `live` keeps: in each, from each
    /// comparison that reads nothing else but literals, and across them the
    /// widest. `hi` is `None` where some case bounds it nowhere above. `None`
    /// where some live case bounds it nowhere below, or none is live.
    fn span(
        &self,
        p: usize,
        q: Option<usize>,
        part: Option<&str>,
        of: Option<&str>,
        live: &dyn Fn(usize) -> bool,
    ) -> Option<(i64, Option<i64>)> {
        widest((0..self.cases()).filter(|c| live(*c)).map(|c| {
            let (lo, hi) = self.bounds(c, p, q, part, of);
            let lo = lo?;
            hi.is_none_or(|h| lo <= h).then_some((lo, hi))
        }))
    }

    /// The bounds case `case` states on `p - q`, or on `p` alone without a
    /// `q`, where `p` is the `part` and `q` the `of` of the names they number.
    fn bounds(
        &self,
        case: usize,
        p: usize,
        q: Option<usize>,
        part: Option<&str>,
        of: Option<&str>,
    ) -> (Option<i64>, Option<i64>) {
        // The factor of `q` in `l - r` when it matches `p - q`'s.
        let want = if q.is_some() { -1 } else { 0 };
        let (mut lo, mut hi): (Option<i64>, Option<i64>) = (None, None);
        for a in self.case(case) {
            // `l - r` as `x * p + y * q + c`.
            let (mut x, mut y, mut c) = (0i64, 0i64, 0i64);
            let mut other = false;
            let sides = [(1i64, &a.l), (-1, &a.r)];
            for (sign, side) in sides {
                for (f, o) in side.terms() {
                    let f = f.saturating_mul(sign);
                    match &o.of {
                        Val::Lit(Lit::Int(v)) => c = c.saturating_add(f.saturating_mul(*v)),
                        Val::Name(j) if o.part.as_deref() == part && j.index() == p => {
                            x = x.saturating_add(f)
                        }
                        Val::Name(j) if o.part.as_deref() == of && Some(j.index()) == q => {
                            y = y.saturating_add(f)
                        }
                        _ => other = true,
                    }
                }
            }
            let op = match (other, x) {
                (false, 1) if y == want => a.op,
                (false, -1) if y == -want => {
                    c = c.saturating_neg();
                    match a.op {
                        BinOp::Lt => BinOp::Gt,
                        BinOp::LtEq => BinOp::GtEq,
                        BinOp::Gt => BinOp::Lt,
                        BinOp::GtEq => BinOp::LtEq,
                        op => op,
                    }
                }
                _ => continue,
            };
            // `p - q op -c`. A literal sum that saturates states nothing.
            let Some(m) = c.checked_neg().filter(|m| m.abs() < i64::MAX / 2) else {
                continue;
            };
            let (l, h) = match op {
                BinOp::Eq => (Some(m), Some(m)),
                BinOp::GtEq => (Some(m), None),
                BinOp::Gt => (Some(m + 1), None),
                BinOp::LtEq => (None, Some(m)),
                BinOp::Lt => (None, Some(m - 1)),
                _ => (None, None),
            };
            lo = lo.max(l);
            hi = match (hi, h) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        (lo, hi)
    }

    /// Each `old(..)` operand the clause reads, once: the `modify`
    /// parameter, the part, and its integer type.
    pub fn olds(&self) -> Vec<(usize, Option<String>, Type)> {
        let mut out: Vec<(usize, Option<String>, Type)> = Vec::new();
        let atoms = self.atoms.iter().chain(self.or.iter().flatten());
        for a in atoms.chain(&self.payload) {
            for (_, o) in a.l.terms().chain(a.r.terms()) {
                let Val::Name(j) = &o.of else { continue };
                let Some(k) = j.index().checked_sub(1 + self.params) else {
                    continue;
                };
                // Every operand of an atom is of the atom's type.
                if !out.iter().any(|(m, p, _)| *m == k && *p == o.part) {
                    out.push((k, o.part.clone(), a.ty.clone()));
                }
            }
        }
        out
    }
}

/// Whose `where` clause: parameter `k`'s of `f`, whose `value` is
/// `Name(k)`; the result's of `f`, whose `value` is `Name(0)` and whose
/// parameter `k` is `Name(k + 1)`; or the `let` of `name`'s, of type `ty`,
/// in a body whose type parameters `bounds` bounds, whose `value` is
/// `Name(0)` and whose `names[j]` is `Name(j + 1)`; or the invariant of the `while` on `line`, whose names are
/// `Name(j)` for `names[j]`.
#[derive(Clone, Copy)]
enum Of<'f> {
    Param(&'f Function, usize),
    Result(&'f Function),
    Let {
        name: &'f str,
        ty: &'f Type,
        bounds: Option<&'f Bounds>,
        names: &'f [(String, Type)],
    },
    /// `proof` where the function has a `proof` block.
    Loop {
        line: usize,
        names: &'f [(String, Type)],
        proof: bool,
    },
}

impl<'f> Of<'f> {
    /// The rule a clause outside the grammar breaks.
    fn form(self) -> crate::rules::Rule {
        match self {
            Of::Param(f, k) => rule!(ClauseForm, param = f.params[k].name.as_str()),
            Of::Result(f) => rule!(ResultClauseForm, name = crate::rules::DeclName(&f.name)),
            Of::Let { name, .. } => rule!(LetClauseForm, name),
            Of::Loop { line, .. } => rule!(InvariantForm, line),
        }
    }

    /// Whether a comparison of the clause may multiply two values: one of a
    /// result clause or a loop invariant of a function with a `proof` block
    /// ([`Product`]).
    fn multiplies(self) -> bool {
        match self {
            Of::Result(f) => !f.proof.is_empty(),
            Of::Loop { proof, .. } => proof,
            Of::Param(..) | Of::Let { .. } => false,
        }
    }

    /// The type of `value`.
    fn subject(self) -> &'f Type {
        match self {
            Of::Param(f, k) => &f.params[k].ty,
            Of::Result(f) => &f.ret,
            Of::Let { ty, .. } => ty,
            Of::Loop { .. } => &Type::Unit,
        }
    }

    /// The bounds of the type parameters the clause may name.
    fn bounds(self) -> Option<&'f Bounds> {
        match self {
            Of::Param(f, _) | Of::Result(f) => Some(&f.type_bounds),
            Of::Let { bounds, .. } => bounds,
            Of::Loop { .. } => None,
        }
    }
}

/// The widest of the bounds `each` holds: `hi` is `None` where one is. `None`
/// where one is `None`, or `each` is empty.
pub fn widest(
    mut each: impl Iterator<Item = Option<(i64, Option<i64>)>>,
) -> Option<(i64, Option<i64>)> {
    let first = each.next()??;
    each.try_fold(first, |(lo, hi), m| {
        let (l, h) = m?;
        Some((lo.min(l), hi.zip(h).map(|(a, b)| a.max(b))))
    })
}

/// What a clause states besides its comparisons: its fact words with their
/// orders, and its opaque atoms. `joined` holds while [`cases`] descends
/// under `||`, where an opaque atom has no place. `orders` tells a fact
/// word's call from an opaque atom's ([`Word::of`]).
struct Rest<'o> {
    facts: Vec<(Word, Type)>,
    opaque: Vec<Stated>,
    products: Vec<Product>,
    payload: Vec<Atom>,
    guarded: Vec<(Vec<Atom>, Vec<Atom>)>,
    bounded: Vec<Bounded>,
    implied: Vec<Implied>,
    frames: Vec<Frame>,
    carries: Vec<Carry>,
    joined: bool,
    orders: &'o crate::order::Names,
}

impl<'o> Rest<'o> {
    fn of(orders: &'o crate::order::Names) -> Rest<'o> {
        Rest {
            facts: Vec::new(),
            opaque: Vec::new(),
            products: Vec::new(),
            payload: Vec::new(),
            guarded: Vec::new(),
            bounded: Vec::new(),
            implied: Vec::new(),
            frames: Vec::new(),
            carries: Vec::new(),
            joined: false,
            orders,
        }
    }

    /// Whether the clause stated nothing but comparisons.
    fn plain(&self) -> bool {
        self.facts.is_empty()
            && self.opaque.is_empty()
            && self.products.is_empty()
            && self.payload.is_empty()
            && self.bounded.is_empty()
            && self.implied.is_empty()
            && self.frames.is_empty()
            && self.carries.is_empty()
    }
}

/// Appends the comparisons of `e`, the clause `of` states in `f` or one of
/// its `&&` operands, to `out`, and the rest it states to `rest`. A result
/// clause with `||` states its comparisons as cases ([`cases`]) and appends
/// none.
fn conjuncts(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
    out: &mut Vec<Atom>,
    rest: &mut Rest<'_>,
) -> Result<(), crate::rules::Rule> {
    match joins(of, e, false) {
        true => cases(of, e, false, decls, rest).map(|_| ()),
        false => conj(of, e, false, decls, out, rest),
    }
}

/// Whether `e`, a result clause or a part of one under `neg`, joins cases
/// with `||`: only then does it need [`cases`], which allocates per case.
fn joins(of: Of, e: &Expr, neg: bool) -> bool {
    match e {
        _ if !matches!(of, Of::Result(_)) => false,
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => joins(of, expr, !neg),
        Expr::Binary {
            op: op @ (BinOp::And | BinOp::Or),
            lhs,
            rhs,
            ..
        } => (*op == BinOp::Or) != neg || joins(of, lhs, neg) || joins(of, rhs, neg),
        _ => false,
    }
}

/// The most cases a result clause's `||` may expand to.
const CASES: usize = 8;

/// The clause `e` of `of` as cases, one of which holds, each a conjunction
/// of comparisons; `neg` where `e` stands under an odd number of `!`. Only a
/// result clause joins cases. The rest it states goes to `rest`.
fn cases(
    of: Of,
    e: &Expr,
    neg: bool,
    decls: &dyn Decls,
    rest: &mut Rest<'_>,
) -> Result<Vec<Vec<Atom>>, crate::rules::Rule> {
    let (op, lhs, rhs) = match e {
        _ if !joins(of, e, neg) => {
            let mut one = Vec::new();
            conj(of, e, neg, decls, &mut one, rest)?;
            return Ok(vec![one]);
        }
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } if fact_under(e, rest.orders).is_none() => return cases(of, expr, !neg, decls, rest),
        Expr::Binary { op, lhs, rhs, .. } if fact_under(e, rest.orders).is_none() => (op, lhs, rhs),
        _ => return Err(form(of, e, rest.orders)),
    };
    let or = (*op == BinOp::Or) != neg;
    let was = rest.joined;
    rest.joined |= or;
    let l = cases(of, lhs, neg, decls, rest);
    let r = cases(of, rhs, neg, decls, rest);
    rest.joined = was;
    let (l, r) = (l?, r?);
    let out: Vec<Vec<Atom>> = match or {
        true => l.into_iter().chain(r).collect(),
        false => (l.iter())
            .flat_map(|a| r.iter().map(move |b| a.iter().chain(b).cloned().collect()))
            .collect(),
    };
    match out.len() <= CASES {
        true => Ok(out),
        false => Err(of.form()),
    }
}

/// The rule a clause `e` of `of` outside the grammar breaks: a fact word
/// under `||` or `!` is only ever a conjunct.
fn form(of: Of, e: &Expr, orders: &crate::order::Names) -> crate::rules::Rule {
    match fact_under(e, orders) {
        Some(word) => rule!(FactConjunct, word = crate::rules::DeclName(&word.0)),
        None => of.form(),
    }
}

/// Appends to `out` the comparisons of `e`, a clause of `of` or a part of
/// one under `neg` that joins no cases, and the rest it states to `rest`.
fn conj(
    of: Of,
    e: &Expr,
    neg: bool,
    decls: &dyn Decls,
    out: &mut Vec<Atom>,
    rest: &mut Rest<'_>,
) -> Result<(), crate::rules::Rule> {
    let windowed = window_parts(e).is_some();
    if matches!(e, Expr::Bounded { .. })
        && !windowed
        && (neg || rest.joined || !matches!(of, Of::Result(_) | Of::Loop { .. }))
    {
        return Err(rule!(BoundedForm));
    }
    if let Some(q) = (!windowed)
        .then(|| bounded(of, e, decls))
        .transpose()?
        .flatten()
    {
        rest.bounded.push(q);
        return Ok(());
    }
    // `C ==> q` in a loop invariant, `C` a conjunction of comparisons.
    if let (
        Expr::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
            ..
        },
        Of::Loop { .. },
        false,
        false,
    ) = (e, of, neg, rest.joined)
    {
        if let Some(q) = bounded(of, rhs, decls)? {
            let (mut pre, mut inner) = (Vec::new(), Rest::of(rest.orders));
            conj(of, lhs, false, decls, &mut pre, &mut inner)?;
            if !inner.plain() || pre.is_empty() {
                return Err(of.form());
            }
            rest.bounded.push(Bounded { pre, ..q });
            return Ok(());
        }
    }
    // `value ==> q` or `!value ==> q` of a `Bool` result, or `value == N ==>
    // q` of an enum's.
    if let (
        Expr::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
            ..
        },
        Of::Result(_),
        false,
        false,
    ) = (e, of, neg, rest.joined)
    {
        let quantified = matches!(&**rhs, Expr::Bounded { .. });
        if let Some((when, ys)) = quantified.then(|| answer(of, lhs, decls)).flatten() {
            let held = match &when {
                Answer::Variant(c) => bind_held(rhs, c, &ys),
                Answer::Bool(_) => None,
            };
            if let Some(mut q) = bounded(of, held.as_ref().unwrap_or(rhs), decls)? {
                if held.is_some() {
                    q.says = spelled(rhs).into();
                }
                q.when = Some(when);
                rest.bounded.push(q);
                return Ok(());
            }
        }
    }
    if let Expr::Forall { var, body, .. } = e {
        let Of::Result(f) = of else {
            return Err(rule!(ForallForm));
        };
        let plain = !neg && !rest.joined;
        if let Some(c) = plain
            .then(|| carry(of, f, var, body, decls, rest.orders))
            .flatten()
        {
            // No walk shows that a body's result has every key an element.
            if c.to == To::Element && !(f.is_intrinsic || f.is_extern) {
                return Err(rule!(FrameOfBody, name = crate::rules::DeclName(&f.name)));
            }
            rest.carries.push(c);
            return Ok(());
        }
        let frame = plain.then(|| frame(of, f, var, body, decls, rest.orders));
        let frame = frame.flatten().ok_or(rule!(ForallForm))?;
        // The walk shows a body keeps every key; no walk shows a guarded
        // frame of a body, and a `forall` is no run-time check.
        if !(f.is_intrinsic || f.is_extern || frame.every) {
            return Err(rule!(FrameOfBody, name = crate::rules::DeclName(&f.name)));
        }
        rest.frames.push(frame);
        return Ok(());
    }
    if let Expr::Binary {
        op: BinOp::Implies,
        lhs,
        rhs,
        ..
    } = e
    {
        let says = spelled(e);
        let form = || rule!(ImpliesForm, clause = says.as_str());
        if neg || rest.joined || !matches!(of, Of::Result(_)) {
            return Err(form());
        }
        let orders = rest.orders;
        // Either side may also compare integers, as an opaque atom: the fact
        // judgment shows one where a variant's facts state it.
        // `p` as an atom, which a refusal quotes as `says`.
        let stated = |p: &Expr, says: &Expr| -> Result<Stated, crate::rules::Rule> {
            {
                let word = Word::of(p, orders).is_some();
                let atom = match (opaque(of, p, false, decls, orders)?, p) {
                    (Some(atom), _) => atom,
                    (None, _) if word => {
                        (atom_of(of, p, false, decls, orders)?).ok_or_else(form)?
                    }
                    (None, Expr::Binary { op, lhs, rhs, .. }) if op.compare().is_some() => {
                        let args = [lhs, rhs].map(|t| term(of, t, decls));
                        let [l, r] = args;
                        Opaque {
                            neg: false,
                            head: Head::Compare(*op),
                            args: vec![l?, r?],
                        }
                    }
                    _ => return Err(form()),
                };
                Ok(Stated {
                    atom,
                    says: spelled(says).into(),
                })
            }
        };
        let side = |x: &Expr| -> Result<Vec<Stated>, crate::rules::Rule> {
            let mut parts = Vec::new();
            split(x, &mut parts);
            parts.into_iter().map(|p| stated(p, p)).collect()
        };
        // Where both sides only compare integers, the integer prover reads it.
        let compares = |x: &Expr| -> Option<Vec<Atom>> {
            let (mut atoms, mut inner) = (Vec::new(), Rest::of(orders));
            conj(of, x, false, decls, &mut atoms, &mut inner).ok()?;
            (inner.plain() && !atoms.is_empty()).then_some(atoms)
        };
        let plain = ![lhs, rhs].iter().any(|x| opaque_in(x, orders));
        let guarded = plain.then(|| compares(lhs).zip(compares(rhs))).flatten();
        let (when, binders) = match variant_premise(of, lhs, decls) {
            Some((atom, binders)) => {
                let says = spelled(lhs).into();
                (vec![Stated { atom, says }], Some(binders))
            }
            None => (side(lhs)?, None),
        };
        // Under `value == C(y1, .., yn)`, the conclusion reads each `y` as
        // [`PAYLOAD`]; a comparison of integers that reads the values of a
        // variant that holds only integers is the integer prover's.
        let then = match binders {
            None => side(rhs)?,
            Some(y) => {
                let c = match &when[0].atom.head {
                    Head::Is { variant, .. } => variant.clone(),
                    _ => unreachable!("a variant premise is an `Is` atom"),
                };
                let int = match crate::types::resolve(of.subject(), decls) {
                    Type::Enum(vs) => (vs.iter().find(|v| v.name == c)).is_some_and(|v| {
                        v.payload
                            .iter()
                            .all(|t| crate::types::resolve(t, decls).is_integral())
                    }),
                    _ => false,
                };
                let mut parts = Vec::new();
                split(rhs, &mut parts);
                let mut then = Vec::new();
                for p in parts {
                    let q = bind_payload(p, &c, &y);
                    match int && payload_read(&q, orders) {
                        true => conj(of, &q, false, decls, &mut Vec::new(), rest)?,
                        false => then.push(stated(&q, p)?),
                    }
                }
                then
            }
        };
        if then.is_empty() {
            return Ok(());
        }
        rest.guarded.extend(guarded);
        rest.implied.push(Implied {
            when,
            then,
            says: says.as_str().into(),
        });
        return Ok(());
    }
    if let Some(atom) = opaque(of, e, neg, decls, rest.orders)? {
        let says = spelled(e);
        if rest.joined {
            return Err(rule!(OpaqueConjunct, clause = says));
        }
        rest.opaque.push(Stated {
            atom,
            says: says.into(),
        });
        return Ok(());
    }
    match e {
        Expr::Call { .. } if !neg => {
            if let Some(fact) = Word::of(e, rest.orders) {
                rest.facts.push(fact);
                return Ok(());
            }
        }
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } if matches!(of, Of::Result(_)) && fact_under(e, rest.orders).is_none() => {
            return conj(of, expr, !neg, decls, out, rest);
        }
        Expr::Binary {
            op: op @ (BinOp::And | BinOp::Or),
            lhs,
            rhs,
            ..
        } if (*op == BinOp::Or) == neg => {
            conj(of, lhs, neg, decls, out, rest)?;
            return conj(of, rhs, neg, decls, out, rest);
        }
        _ => {}
    }
    if let Some(atom) = same(of, e, neg, decls) {
        let says = spelled(e);
        if rest.joined {
            return Err(rule!(OpaqueConjunct, clause = says));
        }
        rest.opaque.push(Stated {
            atom,
            says: says.into(),
        });
        return Ok(());
    }
    let Expr::Binary { op, lhs, rhs, .. } = e else {
        return Err(form(of, e, rest.orders));
    };
    op.compare().ok_or_else(|| form(of, e, rest.orders))?;
    let op = match neg {
        false => *op,
        true => negated(*op),
    };
    if of.multiplies() && !rest.joined && multiplies(e) {
        let mut ty = None;
        let (l, r) = (
            poly(of, lhs, decls, &mut ty)?,
            poly(of, rhs, decls, &mut ty)?,
        );
        if !matches!(ty, None | Some(Type::Int)) {
            return Err(of.form());
        }
        let r = (r.into_iter()).map(|(k, m)| Some((k.checked_neg()?, m)));
        let sum = (l.into_iter().map(Some).chain(r)).collect::<Option<_>>();
        rest.products.push(Product {
            sum: sum.ok_or_else(|| of.form())?,
            op,
        });
        return Ok(());
    }
    let (mut l, mut r, mut ty) = (None, None, None);
    side(of, lhs, 1, decls, &mut l, &mut ty)?;
    side(of, rhs, 1, decls, &mut r, &mut ty)?;
    let ty = ty.unwrap_or(Type::Int);
    let (Some(l), Some(r)) = (l, r) else {
        return Err(of.form());
    };
    let sum = |s: &Side| s.alone().is_none();
    if ty != Type::Int && (sum(&l) || sum(&r)) {
        return Err(of.form());
    }
    let atom = Atom { l, op, r, ty };
    match atom.reads_payload() {
        true if rest.joined => Err(of.form()),
        true => Ok(rest.payload.push(atom)),
        false => Ok(out.push(atom)),
    }
}

/// The read of an element, `xs[i]`, as the parser writes it.
const AT: &str = "@at";

/// Whether `e`, a part of the conclusion under `value == C(y)` with `y`
/// read as [`PAYLOAD`], is a comparison of integers the integer prover
/// reads: it reads the payload, and no element or other opaque atom.
fn payload_read(e: &Expr, orders: &crate::order::Names) -> bool {
    let Expr::Binary { op, .. } = e else {
        return false;
    };
    let mut read = false;
    crate::ast::each_expr_in(e, &mut |x| {
        read |= matches!(x, Expr::Call { name, .. } if name == PAYLOAD);
        !read
    });
    op.compare().is_some() && read && !is_opaque(e, orders)
}

/// The parts of `all(k in 0..n, k != i ==> l == r)`, the guard `k != i`
/// (or `i != k`) optional, where `l` and `r` read an element each: `k`, `n`,
/// `i`, and the arrays and indices of `l` and `r`. Allocates nothing.
#[allow(clippy::type_complexity)]
fn window_parts(e: &Expr) -> Option<(&str, &Expr, Option<&Expr>, [(&Expr, &Expr); 2])> {
    let Expr::Bounded {
        any: false,
        var,
        lo,
        hi,
        body,
        ..
    } = e
    else {
        return None;
    };
    if !matches!(**lo, Expr::Int(0, _)) {
        return None;
    }
    let bound = |x: &Expr| matches!(x, Expr::Var { name, .. } if name == var);
    let (skip, eq) = match &**body {
        Expr::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
            ..
        } => match &**lhs {
            Expr::Binary {
                op: BinOp::NotEq,
                lhs: a,
                rhs: b,
                ..
            } if bound(a) != bound(b) => (Some(if bound(a) { &**b } else { &**a }), &**rhs),
            _ => return None,
        },
        b => (None, b),
    };
    let Expr::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
        ..
    } = eq
    else {
        return None;
    };
    Some((var, hi, skip, [element(lhs)?, element(rhs)?]))
}

/// The array and the index of `x`, where it is an element read `xs[i]`.
fn element(x: &Expr) -> Option<(&Expr, &Expr)> {
    match x {
        Expr::Call { name, args, .. } if name == AT => match args.as_slice() {
            [xs, i] => Some((xs, i)),
            _ => None,
        },
        _ => None,
    }
}

/// `e`, a part of a clause of `of`, as the comparison of two windows of
/// arrays ([`Term::Window`]): `all(k in 0..n, k != i ==> xs[from + k] ==
/// ys[k])`, the guard optional, `from` (or `k + from`) on either side or
/// neither, where `xs` and `ys` are arrays of any element type, names or
/// `old(..)` of one, and `n`, `i` and `from` integer sums that do not read
/// `k`. `None` where `e` has no such shape.
fn window(of: Of, e: &Expr, decls: &dyn Decls) -> Result<Option<Opaque>, crate::rules::Rule> {
    let Some((var, n, skip, [l, r])) = window_parts(e) else {
        return Ok(None);
    };
    let says = spelled(e);
    let window_form = |_| rule!(WindowForm, clause = says.as_str());
    window_shape(of, var, n, skip, [l, r], decls)
        .map(Some)
        .map_err(window_form)
}

/// The windows of [`window`]'s parts; the error is any form.
fn window_shape(
    of: Of,
    var: &str,
    n: &Expr,
    skip: Option<&Expr>,
    [l, r]: [(&Expr, &Expr); 2],
    decls: &dyn Decls,
) -> Result<Opaque, crate::rules::Rule> {
    let reads_var = |x: &Expr| {
        let mut found = false;
        crate::ast::each_expr_in(x, &mut |y| {
            found |= matches!(y, Expr::Var { name, .. } if name == var);
            !found
        });
        found
    };
    let sum = |x: &Expr| -> Result<Side, crate::rules::Rule> {
        if reads_var(x) {
            return Err(of.form());
        }
        let (mut s, mut ty) = (None, None);
        side(of, x, 1, decls, &mut s, &mut ty)?;
        match (s, ty) {
            (Some(s), None | Some(Type::Int)) => Ok(s),
            _ => Err(of.form()),
        }
    };
    // The offset of an index: none for `k`, `m` for `k + m` or `m + k`.
    let offset = |i: &Expr| -> Result<Option<Side>, crate::rules::Rule> {
        let bound = |x: &Expr| matches!(x, Expr::Var { name, .. } if name == var);
        match i {
            _ if bound(i) => Ok(None),
            Expr::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
                ..
            } if bound(lhs) != bound(rhs) => {
                let m = if bound(lhs) { rhs } else { lhs };
                sum(m).map(Some)
            }
            _ => Err(of.form()),
        }
    };
    let arr = |xs: &Expr| -> Result<Operand, crate::rules::Rule> {
        match term(of, xs, decls)? {
            Term::Side(s) => match s.alone() {
                Some(o) if o.part.is_none() => Ok(o.clone()),
                _ => Err(of.form()),
            },
            _ => Err(of.form()),
        }
    };
    let (mut a, mut b) = ((arr(l.0)?, offset(l.1)?), (arr(r.0)?, offset(r.1)?));
    if a.1.is_none() && b.1.is_some() {
        std::mem::swap(&mut a, &mut b);
    }
    if b.1.is_some() {
        return Err(of.form());
    }
    let (len, skip) = (sum(n)?, skip.map(sum).transpose()?);
    let window = |(arr, from): (Operand, Option<Side>)| Term::Window {
        arr,
        from,
        len: len.clone(),
        skip: skip.clone(),
    };
    Ok(Opaque {
        neg: false,
        head: Head::Compare(BinOp::Eq),
        args: vec![window(a), window(b)],
    })
}

/// Whether `e` is an opaque atom: a call that is no fact word, `old`,
/// `decreases` or element read, a comparison a side of which reads an
/// element, or the comparison of two windows ([`window`]); under `!` or not.
fn is_opaque(e: &Expr, orders: &crate::order::Names) -> bool {
    let reads_at = |e: &Expr| {
        let mut found = false;
        crate::ast::each_expr_in(e, &mut |x| {
            found |= matches!(x, Expr::Call { name, .. } if name == AT);
            !found
        });
        found
    };
    match e {
        Expr::Bounded { .. } => window_parts(e).is_some(),
        Expr::Unary {
            op: UnOp::Not,
            expr,
            ..
        } => is_opaque(expr, orders),
        Expr::Call { name, .. } => {
            name != OLD && name != DECREASES && name != AT && Word::of(e, orders).is_none()
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            op.compare().is_some() && (reads_at(lhs) || reads_at(rhs))
        }
        _ => false,
    }
}

/// `e`, a clause of `of` or a part of one under `neg`, as an opaque atom;
/// `None` where it is none ([`is_opaque`]).
fn opaque(
    of: Of,
    e: &Expr,
    neg: bool,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Option<Opaque>, crate::rules::Rule> {
    if !is_opaque(e, orders) {
        return Ok(None);
    }
    atom_of(of, e, neg, decls, orders)
}

/// `e` as an opaque atom, a fact word's call included: under `==>` a word
/// is a predicate call as any other.
fn atom_of(
    of: Of,
    e: &Expr,
    neg: bool,
    decls: &dyn Decls,
    orders: &crate::order::Names,
) -> Result<Option<Opaque>, crate::rules::Rule> {
    let (head, args): (Head, Vec<&Expr>) = match e {
        Expr::Unary { expr, .. } => return opaque(of, expr, !neg, decls, orders),
        Expr::Bounded { .. } => {
            let atom = window(of, e, decls)?;
            return Ok(atom.map(|a| Opaque { neg, ..a }));
        }
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } => (
            Head::Call(
                name.clone(),
                type_args.iter().cloned().map(Into::into).collect(),
            ),
            args.iter().collect(),
        ),
        Expr::Binary { op, lhs, rhs, .. } => (Head::Compare(*op), vec![&**lhs, &**rhs]),
        _ => return Ok(None),
    };
    let args = (args.into_iter())
        .map(|a| term(of, a, decls))
        .collect::<Result<_, _>>()?;
    Ok(Some(Opaque { neg, head, args }))
}

/// `e` as an argument of an opaque atom of the clause `of`: an element
/// `xs[i]` with an integer sum for `i`, the value of the result's variant
/// ([`PAYLOAD`]), a name of any type, or an integer sum. An array of a result
/// clause may be `old(..)` of a parameter.
fn term(of: Of, e: &Expr, decls: &dyn Decls) -> Result<Term, crate::rules::Rule> {
    let named = |e: &Expr| {
        let (name, old) = match e {
            Expr::Var { name, .. } => (name, false),
            Expr::Call { name, args, .. } if name == OLD => match args.as_slice() {
                [Expr::Var { name, .. }] => (name, true),
                _ => return Err(of.form()),
            },
            _ => return Err(of.form()),
        };
        let (j, ty) = sibling(of, name, old)?;
        let of = Val::Name(Name(j as u32));
        Ok((Operand { of, part: None }, ty))
    };
    let seq = |e: &Expr| {
        let (xs, ty) = named(e)?;
        match crate::types::resolve(ty, decls).is_seq() {
            true => Ok(xs),
            false => Err(of.form()),
        }
    };
    let sum = |e: &Expr| {
        let (mut s, mut t) = (None, None);
        side(of, e, 1, decls, &mut s, &mut t)?;
        s.ok_or_else(|| of.form())
    };
    match e {
        Expr::Call { name, args, .. } if name == AT => {
            let [xs, i] = args.as_slice() else {
                return Err(of.form());
            };
            Ok(Term::At(seq(xs)?, sum(i)?))
        }
        Expr::Call { name, args, .. } if name == PAYLOAD => match args.as_slice() {
            [o, Expr::Var { .. }, Expr::Int(i, _), Expr::Int(..)] if *i >= 0 => {
                Ok(Term::Payload(named(o)?.0, *i as usize))
            }
            _ => Err(of.form()),
        },
        Expr::Var { .. } => Ok(Term::Side(Side::one(named(e)?.0))),
        Expr::Call { name, .. } if name == OLD => Ok(Term::Side(Side::one(named(e)?.0))),
        _ => {
            let (mut s, mut t) = (None, None);
            match side(of, e, 1, decls, &mut s, &mut t) {
                Ok(()) => Ok(Term::Side(s.ok_or_else(|| of.form())?)),
                // A field of a name, of any type: `self.items`.
                Err(r) => field_term(of, e, decls).ok_or(r),
            }
        }
    }
}

/// `p.f`, a field of a name of the clause `of` of any type, as a term.
fn field_term(of: Of, e: &Expr, decls: &dyn Decls) -> Option<Term> {
    let Expr::Field { expr, field, .. } = e else {
        return None;
    };
    let Expr::Var { name, .. } = &**expr else {
        return None;
    };
    let (j, ty) = sibling(of, name, false).ok()?;
    let base = crate::types::resolve(ty, decls);
    let fields = crate::types::record_fields(&base, decls)?;
    fields.iter().find(|x| x.name == *field)?;
    let of = Val::Name(Name(j as u32));
    let part = Some(field.clone());
    Some(Term::Side(Side::one(Operand { of, part })))
}

/// The comparison that holds exactly where `op` fails.
fn negated(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::GtEq,
        BinOp::LtEq => BinOp::Gt,
        BinOp::Gt => BinOp::LtEq,
        BinOp::GtEq => BinOp::Lt,
        BinOp::Eq => BinOp::NotEq,
        BinOp::NotEq => BinOp::Eq,
        op => op,
    }
}

/// Appends to `out` the operands of `e`, one side of a comparison in the
/// clause `of` states, each times `factor`. Every operand that is no literal
/// is of the one integer type `ty`, which the first such sets. A side is a sum of differences of terms; a term
/// is an operand, a literal multiple of a term, or a negated term.
fn side(
    of: Of,
    e: &Expr,
    factor: i64,
    decls: &dyn Decls,
    out: &mut Option<Side>,
    ty: &mut Option<Type>,
) -> Result<(), crate::rules::Rule> {
    let times = |k: i64| factor.checked_mul(k).ok_or_else(|| of.form());
    if let Some(n) = constant(of, e) {
        Side::push(out, (factor, Operand::of(Val::Lit(Lit::Const(n)))));
        return Ok(());
    }
    match e {
        Expr::Binary { op, lhs, rhs, .. } => match op {
            BinOp::Add => {
                side(of, lhs, factor, decls, out, ty)?;
                side(of, rhs, factor, decls, out, ty)
            }
            BinOp::Sub => {
                side(of, lhs, factor, decls, out, ty)?;
                side(of, rhs, times(-1)?, decls, out, ty)
            }
            BinOp::Mul => match (literal(lhs), literal(rhs)) {
                (Some(k), _) => side(of, rhs, times(k)?, decls, out, ty),
                (None, Some(k)) => side(of, lhs, times(k)?, decls, out, ty),
                (None, None) => {
                    let (a, b) = (spelled(lhs), spelled(rhs));
                    Err(rule!(ClauseProduct, a, b))
                }
            },
            _ => Err(of.form()),
        },
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } if literal(e).is_none() => side(of, expr, times(-1)?, decls, out, ty),
        _ => {
            let (o, t) = operand(of, e, decls)?;
            match (t, &*ty) {
                (Some(t), Some(u)) if t != *u => return Err(of.form()),
                (Some(t), None) => *ty = Some(t),
                _ => {}
            }
            Side::push(out, (factor, o));
            Ok(())
        }
    }
}

/// The constant of the instance that `e` is in the clause `of` of a function: a
/// const parameter of it, or arithmetic over one and other constants. `None`
/// where `e` reads a value, or names no const parameter.
fn constant(of: Of, e: &Expr) -> Option<crate::ast::Norm> {
    use crate::ast::{Kind, Norm};
    let (Of::Param(f, _) | Of::Result(f)) = of else {
        return None;
    };
    let named = |n: &str| {
        let tp = f.type_params.iter().find(|tp| tp.name == n);
        tp.is_some_and(|tp| matches!(tp.kind, Kind::Const { .. }))
            && f.params.iter().all(|p| p.name != n)
    };
    fn norm(e: &Expr, named: &dyn Fn(&str) -> bool) -> Option<Norm> {
        match e {
            Expr::Int(n, _) => Some(Norm::lit(i128::from(*n))),
            Expr::Var { name, .. } if named(name) => Some(Norm::param(name.to_string())),
            Expr::Binary { op, lhs, rhs, .. } => {
                let step = match op {
                    BinOp::Add => Norm::add,
                    BinOp::Sub => Norm::sub,
                    BinOp::Mul => Norm::mul,
                    BinOp::Div => Norm::div,
                    BinOp::Rem => Norm::rem,
                    _ => return None,
                };
                Some(step(&norm(lhs, named)?, &norm(rhs, named)?))
            }
            _ => None,
        }
    }
    (f.type_params
        .iter()
        .any(|tp| matches!(tp.kind, Kind::Const { .. })))
    .then(|| norm(e, &named))
    .flatten()
    .filter(Norm::mentions_param)
}

/// The integer literal `e` is, negated or not.
fn literal(e: &Expr) -> Option<i64> {
    match e {
        Expr::Int(n, _) => Some(*n),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => n.checked_neg(),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `e` multiplies two values that are no literals.
fn multiplies(e: &Expr) -> bool {
    let mut found = false;
    crate::ast::each_expr_in(e, &mut |x| {
        found |= matches!(x, Expr::Binary { op: BinOp::Mul, lhs, rhs, .. }
            if literal(lhs).is_none() && literal(rhs).is_none());
        !found
    });
    found
}

/// The monomials of `e`, one side of a comparison of the clause `of` that
/// may multiply values ([`Product`]): each a factor times the product of
/// its operands, which [`side`] reads.
fn poly(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
    ty: &mut Option<Type>,
) -> Result<Vec<(i64, Vec<Operand>)>, crate::rules::Rule> {
    let scale = |p: Vec<(i64, Vec<Operand>)>, k: i64| {
        (p.into_iter())
            .map(|(c, m)| Some((c.checked_mul(k)?, m)))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| of.form())
    };
    match e {
        Expr::Binary { op, lhs, rhs, .. } if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) => {
            let (l, r) = (poly(of, lhs, decls, ty)?, poly(of, rhs, decls, ty)?);
            match op {
                BinOp::Add => Ok([l, r].concat()),
                BinOp::Sub => Ok([l, scale(r, -1)?].concat()),
                _ => (l.iter())
                    .flat_map(|(a, x)| {
                        r.iter()
                            .map(move |(b, y)| Some((a.checked_mul(*b)?, [&x[..], y].concat())))
                    })
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| of.form()),
            }
        }
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } if literal(e).is_none() => scale(poly(of, expr, decls, ty)?, -1),
        _ => {
            let mut s = None;
            side(of, e, 1, decls, &mut s, ty)?;
            let s = s.ok_or_else(|| of.form())?;
            Ok(s.terms().map(|(k, o)| (*k, vec![o.clone()])).collect())
        }
    }
}

/// The first fact word `e` calls, at any depth.
fn fact_under(e: &Expr, orders: &crate::order::Names) -> Option<Word> {
    let mut found = None;
    crate::ast::each_expr_in(e, &mut |x| {
        found = found.take().or_else(|| Some(Word::of(x, orders)?.0));
        found.is_none()
    });
    found
}

/// The word of a result clause that names a value where the call starts:
/// `old(e)`. `@` is no identifier character, so only the parser writes it.
pub const OLD: &str = "@old";

/// The name a loop's rule gives the value the `modify` parameter `param` had
/// where the call started, `old(param)`: no program spells it.
pub fn old_name(param: &str) -> String {
    format!("old({param})")
}

/// Each name `e` reads as `old(name)`.
pub fn olds_in(e: &Expr) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    crate::ast::each_expr_in(e, &mut |x| {
        if let Expr::Call { name, args, .. } = x {
            if let (OLD, [Expr::Var { name, .. }]) = (name.as_str(), args.as_slice()) {
                if !out.contains(name) {
                    out.push(name.clone());
                }
            }
        }
        true
    });
    out
}

/// The word of a loop clause that names its measure: `decreases(m)`.
const DECREASES: &str = "@decreases";

/// The call a clause's word `name` stands for, in every clause of a function and of a
/// loop: a declared function of that name is not callable there.
pub fn word(name: &str) -> Option<&'static str> {
    [OLD, DECREASES].into_iter().find(|w| w[1..] == *name)
}

/// The callee `name` as a source writes it: a clause's [`word`] without its mark.
pub fn written(name: &str) -> &str {
    match name {
        OLD | DECREASES => &name[1..],
        _ => name,
    }
}

/// One side of a comparison in the clause `of` states in `f`, with its
/// integer type; `None` for a literal, which takes the other side's.
fn operand(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let Expr::Call {
        name,
        type_args,
        args,
        ..
    } = e
    else {
        return read(of, e, decls, false);
    };
    if name == PAYLOAD {
        return payload(of, args, decls);
    }
    match (name == OLD, of, type_args.as_slice(), args.as_slice()) {
        (true, Of::Result(_), [], [e]) => read(of, e, decls, true),
        (true, Of::Result(_), _, _) => Err(of.form()),
        (true, ..) => Err(rule!(OldOutside)),
        (false, ..) => Err(of.form()),
    }
}

/// The spelling of the integer a `Some` result holds in a result clause:
/// `@some(value)`. The `y` of `value == C(y) ==>` reads as it. `@` is no
/// identifier character, so only the compiler writes it: the erasure of a
/// value type ([`crate::ctor`]), where `Option<Index<xs>>` states
/// `@some(value) < xs.length`, and [`bind_payload`].
pub const PAYLOAD: &str = "@some";

/// [`operand`] of `@some(value)` in the clause `of`: the integer the
/// result holds where it is `Some`, as the part [`PAYLOAD`] of `Name(0)`.
fn payload(
    of: Of,
    args: &[Expr],
    decls: &dyn Decls,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let (
        Of::Result(_),
        [Expr::Var { name, .. }, Expr::Var { name: c, .. }, Expr::Int(i, _), Expr::Int(..)],
    ) = (of, args)
    else {
        return Err(of.form());
    };
    let Type::Enum(vs) = crate::types::resolve(of.subject(), decls) else {
        return Err(of.form());
    };
    let at = (vs.iter().find(|v| v.name == *c))
        .and_then(|v| v.payload.get(usize::try_from(*i).ok()?))
        .map(|p| crate::types::resolve(p, decls));
    match at.filter(|p| name == "value" && p.is_integral()) {
        Some(p) => Ok((
            Operand {
                of: Val::Name(Name(0)),
                part: Some(payload_part(c, *i as usize)),
            },
            Some(p),
        )),
        None => Err(of.form()),
    }
}

/// [`operand`] of `e`, a literal or a read of a name, inside `old(..)`
/// where `old`.
fn read(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
    old: bool,
) -> Result<(Operand, Option<Type>), crate::rules::Rule> {
    let form = || of.form();
    let lit = |n: Option<i64>| {
        let of = Val::Lit(Lit::Int(n.filter(|_| !old).ok_or_else(form)?));
        Ok((Operand { of, part: None }, None))
    };
    let integer = |t: Type| match t.is_integral() {
        true => Ok(t),
        false => Err(form()),
    };
    let (name, part) = match e {
        Expr::Int(n, _) => return lit(Some(*n)),
        Expr::Unary {
            op: UnOp::Neg,
            expr,
            ..
        } => match &**expr {
            Expr::Int(n, _) => return lit(n.checked_neg()),
            _ => return Err(form()),
        },
        Expr::Var { name, .. } => (name, None),
        Expr::Field { expr, field, .. } => match &**expr {
            Expr::Var { name, .. } => (name, Some(field.clone())),
            // A field's length, one level deep: `value.shape.length`.
            Expr::Field { expr, field: f, .. } if crate::prelude::is_length(field) => match &**expr
            {
                Expr::Var { name, .. } => (name, Some(format!("{f}.{field}"))),
                _ => return Err(form()),
            },
            _ => return Err(form()),
        },
        _ => return Err(form()),
    };
    let (j, ty) = sibling(of, name, old)?;
    let length = crate::prelude::LENGTH;
    // `x.length` on a user type reads the part its `impl Length` states.
    let part = match part {
        Some(p) if p == length => match crate::types::length_part(ty, decls) {
            Some(m) if m != length => Some(m.to_string()),
            _ => Some(p),
        },
        p => p,
    };
    let base = crate::types::resolve(ty, decls);
    let field = |name: &str| {
        let fs = crate::types::record_fields(&base, decls).ok_or_else(form)?;
        let t = &fs.iter().find(|x| x.name == name).ok_or_else(form)?.ty;
        Ok(crate::types::resolve(t, decls))
    };
    let measured = |t: &Type, part: &str| match crate::prelude::measured_by(part) {
        Some(crate::prelude::Role::Length) => crate::types::length_part(t, decls) == Some(length),
        r => r.is_some_and(|r| crate::prelude::built_in(r.name(), t)),
    };
    let ty = match part.as_deref() {
        None => integer(base)?,
        Some(p) if measured(&base, p) => Type::Int,
        Some(p) => match p.split_once('.') {
            Some((f, len)) if measured(&field(f)?, len) => Type::Int,
            Some(_) => return Err(form()),
            None => integer(field(p)?)?,
        },
    };
    let of = Val::Name(Name(j as u32));
    Ok((Operand { of, part }, Some(ty)))
}
/// Whether `decl` is a validated integer type: a construction of it from a
/// name is a check row ([`Guard::Scalar`]).
pub fn integer_rule(decl: &TypeDecl) -> bool {
    decl.predicate.is_some()
        && decl.type_params.is_empty()
        && crate::validate::width(&decl.base).is_some()
}

/// The name `rhs` constructs a validated integer type from at run time, and
/// the type: `T(consume n)`. A constant the checker proved is a
/// [`Callee::Proven`] call and has no row.
pub fn scalar_arg(rhs: &Rhs, decls: &dyn Decls) -> Option<(Name, String)> {
    let Rhs::Call {
        callee,
        args,
        kind: Callee::Named,
        ..
    } = rhs
    else {
        return None;
    };
    let [(Arg::Val(Val::Name(n)), _)] = args.as_slice() else {
        return None;
    };
    integer_rule(decls.decl(callee)?).then(|| (*n, callee.clone()))
}

/// The comparisons the rule of the validated integer type `decl` states of
/// every value of it, over `Val::Name(Name(0))` for `value` ([`Atom::with`]),
/// and whether they are the whole rule. Each `&&` operand that compares
/// `value` or an integer literal the base holds is one. Any other operand
/// states none: a `||`, arithmetic, which wraps, `=~` or a call. `None` where
/// [`integer_rule`] is false.
pub fn scalar_rule(decl: &TypeDecl) -> Option<(Vec<Atom>, bool)> {
    if !integer_rule(decl) {
        return None;
    }
    let mut atoms = Vec::new();
    let whole = scalar_conjuncts(decl.predicate.as_ref()?, &decl.base, &mut atoms);
    Some((atoms, whole))
}

/// Appends the comparisons of `e`, one `&&` operand of a rule over `value`
/// of the integer type `ty`, and answers whether they are all of `e`.
fn scalar_conjuncts(e: &Expr, ty: &Type, out: &mut Vec<Atom>) -> bool {
    let Expr::Binary { op, lhs, rhs, .. } = e else {
        return false;
    };
    if *op == BinOp::And {
        let l = scalar_conjuncts(lhs, ty, out);
        return scalar_conjuncts(rhs, ty, out) && l;
    }
    let Some((bits, signed)) = crate::validate::width(ty) else {
        return false;
    };
    let lit = |k: i64| (crate::validate::wrap(k, bits, signed) == k).then(|| Val::Lit(Lit::Int(k)));
    let operand = |e: &Expr| {
        let of = match e {
            Expr::Var { name, .. } if name == "value" => Val::Name(Name(0)),
            Expr::Int(k, _) => lit(*k)?,
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } => match &**expr {
                Expr::Int(k, _) => lit(k.checked_neg()?)?,
                _ => return None,
            },
            _ => return None,
        };
        Some(Operand { of, part: None })
    };
    match (op.compare(), operand(lhs), operand(rhs)) {
        (Some(_), Some(l), Some(r)) => {
            out.push(Atom {
                l: Side::one(l),
                op: *op,
                r: Side::one(r),
                ty: ty.clone(),
            });
            true
        }
        _ => false,
    }
}

/// The name `name` names in the clause `of`, inside `old(..)` where `old`,
/// as [`Of`] numbers it, and its declared type. `value` is the clause's own
/// subject. A parameter clause may name an earlier `read` parameter, a
/// result clause any `read` or `modify` parameter, and a `let` clause or an
/// invariant a local name in scope.
fn sibling<'f>(of: Of<'f>, name: &str, old: bool) -> Result<(usize, &'f Type), crate::rules::Rule> {
    let (f, before, shift) = match of {
        Of::Result(_) if name == "value" && old => return Err(of.form()),
        Of::Param(_, k) if name == "value" => return Ok((k, of.subject())),
        Of::Result(_) | Of::Let { .. } if name == "value" => return Ok((0, of.subject())),
        Of::Let {
            name: binding,
            names,
            ..
        } => {
            let at = names.iter().position(|(n, _)| n == name);
            return match at {
                Some(j) => Ok((j + 1, &names[j].1)),
                None => Err(rule!(LetClauseName, binding, name)),
            };
        }
        Of::Loop { line, names, .. } => {
            let at = names.iter().position(|(n, _)| match old {
                true => *n == old_name(name),
                false => n == name,
            });
            return match at {
                Some(j) => Ok((j, &names[j].1)),
                None if old => Err(rule!(OldOutside)),
                None => Err(rule!(InvariantName, line, name)),
            };
        }
        Of::Param(f, k) => (f, k, 0),
        Of::Result(f) => (f, f.params.len(), 1),
    };
    let at = f.params[..before].iter().position(|p| p.name == name);
    let fname = crate::rules::DeclName(&f.name);
    match (at, of) {
        (None, Of::Param(_, k)) if f.params[k].name == name => Err(rule!(ClauseOwn, param = name)),
        (None, Of::Param(_, k)) => Err(rule!(ClauseLater, param = f.params[k].name.as_str(), name)),
        (None, _) => Err(rule!(ResultClauseName, name = fname, param = name)),
        // A `modify` parameter is its value at the return, or where the call
        // starts inside `old(..)`; a `read` one is the same at both.
        (Some(j), Of::Result(_)) if f.params[j].capability == Capability::Modify => {
            let at = if old { shift + f.params.len() } else { shift };
            Ok((j + at, &f.params[j].ty))
        }
        // An intrinsic has no body to change a `consume` parameter: `push`
        // states the element it appends.
        (Some(j), Of::Result(_))
            if f.is_intrinsic && f.params[j].capability == Capability::Consume =>
        {
            Ok((j + shift, &f.params[j].ty))
        }
        // The body proves the clause again after each write of the
        // `modify` parameter while the clause's own is read later.
        (Some(j), Of::Param(..)) if f.params[j].capability == Capability::Modify => {
            Ok((j + shift, &f.params[j].ty))
        }
        (Some(j), _) if f.params[j].capability != Capability::Read => {
            let cap = f.params[j].capability.word();
            Err(match of {
                Of::Param(_, k) => {
                    rule!(ClauseChanges, param = f.params[k].name.as_str(), name, cap)
                }
                _ => rule!(ResultClauseChanges, name = fname, param = name, cap),
            })
        }
        (Some(j), _) => Ok((j + shift, &f.params[j].ty)),
    }
}
