//! The runtime checks a row can carry ([`super::St::Check`]).

use std::sync::Arc;

use super::{Arg, Callee, Lit, Name, Place, Rhs, Val};
use crate::ast::{BinOp, Bounds, Capability, Expr, FnId, Function, Stmt, Type, TypeDecl, UnOp};
use crate::rules::rule;
use crate::trap::Rule;
use crate::types::Decls;

mod bounded;
mod clauses;
mod flows;
mod opaque;
mod parse;
mod scalar;

pub use bounded::*;
pub use clauses::*;
pub use flows::*;
pub use opaque::*;
pub use parse::*;
pub use scalar::*;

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
    /// As [`Why::NoProof`], but the search for the proof ended at its limit, so
    /// a shorter function may have one.
    GaveUp,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Site {
    pub line: usize,
    pub ordinal: u32,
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
