//! The warning for `where` clauses that nothing passes: comparisons that
//! contradict each other. Such a clause is accepted, and every fact under it
//! holds of no value, so a proof that assumes it shows nothing.
//!
//! [`Sample`] looks for values that pass first. Where it finds none, the search
//! is [`crate::vcgen`]'s, over each declaration's own comparisons, its
//! parameters' types included. It warns only where it finds a
//! certificate, so a contradiction it misses is silent and no clause that
//! some value passes is warned of. A theorem's premises are not read: a lemma
//! from premises that cannot hold together is a proof by contradiction.

use vyrn_frontend::ast::{
    BinOp, Capability, Expr, Function, Name as ModuleKey, Param, Program, Type, TypeDecl, UnOp,
};
use vyrn_frontend::core::check::{self, Atom, Ensures, Operand, Side};
use vyrn_frontend::core::{Lit, Name, Val};
use vyrn_frontend::diagnostics::Diagnostic;
use vyrn_frontend::prelude::is_length;
use vyrn_frontend::rule;
use vyrn_frontend::rules::DeclName;
use vyrn_frontend::types::{record_fields, resolved};

use crate::model::{bounds, compared, lit_in, window, Poly, Types};
use crate::vcgen::{scaled, Reach};

/// A warning for each function and each type of `program`, whose types are
/// `types`, that has clauses that contradict each other. A std module's are
/// left out: that module's own check warns of them.
pub(crate) fn warnings(program: &Program, types: &Types) -> Vec<Diagnostic> {
    let claused =
        |f: &Function| f.ret_clause.is_some() || f.params.iter().any(|p| p.clause.is_some());
    let mut stated: Vec<(&Option<ModuleKey>, Diagnostic)> = Vec::new();
    // Clauses are few and mostly the root's, so each asks for its module.
    let own = |m: &Option<ModuleKey>| {
        m.as_deref()
            .is_none_or(|k| !crate::core::std_modules(program).any(|s| s == k))
    };
    for d in &program.type_decls {
        if d.predicate.is_some() && own(&d.module) {
            stated.extend(of_type(program, types, d).map(|w| (&d.module, w)));
        }
    }
    for f in &program.functions {
        if claused(f) && own(&f.module) {
            stated.extend(of_function(program, types, f).map(|w| (&f.module, w)));
        }
    }
    let mut out: Vec<Diagnostic> = Vec::new();
    for (module, d) in stated {
        let mut d = d.in_file(module.clone());
        d.speak(&program.spellings);
        // A generic declaration's copies share its line and its sentence.
        let same = |x: &Diagnostic| (&x.file, x.line, &x.message) == (&d.file, d.line, &d.message);
        if !out.iter().any(same) {
            out.push(d);
        }
    }
    out
}

/// The warning of the type `d` where no value passes its rule.
fn of_type(program: &Program, types: &Types, d: &TypeDecl) -> Option<Diagnostic> {
    let mut sample = Sample::new(types, &[], &d.base);
    if sample.passes(|s| s.ruled(d, Sample::RESULT)) {
        return None;
    }
    let mut facts = Facts::default();
    facts.rule(program, types, d, 0, "value");
    let why = facts.clash()?.why;
    let rule = rule!(TypeClash, name = DeclName(&d.name), why);
    Some(Diagnostic::advice(d.line, 0, "check", rule))
}

/// The warning of `f` where no argument passes its parameters' clauses, or
/// else where no result passes its result clause.
fn of_function(program: &Program, types: &Types, f: &Function) -> Option<Diagnostic> {
    // Parameter `k` is name `k` where the call starts, and where a return
    // stands too unless the body may change it; then its value there is name
    // `n + k`. The result is name `2 * n`.
    let mut sample = Sample::new(types, &f.params, &f.ret);
    if sample.passes(|s| s.entered(f) && s.returned(f)) {
        return None;
    }
    let n = f.params.len();
    let spoken = |x: Name| match x.index() {
        k if k < n => f.params[k].name.to_string(),
        _ => "value".to_string(),
    };
    let mut facts = Facts::default();
    for (k, p) in f.params.iter().enumerate() {
        if let Some(d) = declared(types, &p.ty) {
            facts.rule(program, types, d, k, &p.name);
        }
    }
    for (k, atoms) in check::clauses(f, types, &program.orders).unwrap_or_default() {
        for a in &atoms {
            facts.atom(
                a,
                &|k| of_length(types, &f.params[k].ty),
                a.said(&spoken),
                Some(k),
            );
        }
    }
    let name = DeclName(&f.name);
    if let Some(c) = facts.clash() {
        // A contradiction of the types alone is the types' own.
        let p = &f.params[c.last?];
        let line = if p.line == 0 { f.line } else { p.line };
        let rule = rule!(ClausesClash, name, why = c.why);
        return Some(Diagnostic::advice(line, p.col, "check", rule));
    }
    let ensures = Ensures::of(f, types, &program.orders, &f.name).ok()??;
    let changed = |k: usize| f.params[k].capability != Capability::Read;
    // The clause numbers the result 0, then each parameter where a return
    // stands, then each `old(..)`.
    let here = |j: usize| {
        Some(Val::Name(name_of(match j.checked_sub(1) {
            None => 2 * n,
            Some(k) if k < n && changed(k) => n + k,
            Some(k) => k % n,
        })))
    };
    let spoken = |x: Name| match x.index() {
        k if k < n && changed(k) => format!("old({})", f.params[k].name),
        k if k < 2 * n => f.params[k % n].name.to_string(),
        _ => "value".to_string(),
    };
    let ty = |k: usize| match k < 2 * n {
        true => of_length(types, &f.params[k % n].ty),
        false => of_length(types, &f.ret),
    };
    if let Some(d) = declared(types, &f.ret) {
        facts.rule(program, types, d, 2 * n, "value");
    }
    // Each case of `||` has to contradict the rest.
    let mut whys = Vec::new();
    for case in 0..ensures.cases() {
        let mut facts = facts.clone();
        for a in ensures.case(case).iter().filter_map(|a| a.with(&here)) {
            facts.atom(&a, &ty, a.said(&spoken), Some(n));
        }
        whys.push(facts.clash().filter(|c| c.last == Some(n))?.why);
    }
    let rule = rule!(ResultClash, name, why = whys.join("; "));
    Some(Diagnostic::advice(ensures.line, 0, "check", rule))
}

/// An integer a clause reads: the name's position ([`Sample::RESULT`] for the
/// result), whether it is its value where the call starts, and the fields
/// read of it, innermost first.
#[derive(Clone, Copy, PartialEq)]
struct Read<'e> {
    of: usize,
    old: bool,
    path: [&'e str; 2],
}

/// A value for each integer some clauses read, moved until each comparison
/// holds. Most clauses are met by such values, found without an allocation,
/// so [`Facts`] is built only for the ones that are not.
struct Sample<'e> {
    types: &'e Types,
    params: &'e [Param],
    ret: &'e Type,
    values: [Option<(Read<'e>, i128)>; 8],
    /// Whether a comparison was moved in this round.
    moved: bool,
}

/// What a clause's `value` stands for, and whether a `modify` parameter reads
/// as its value where the call starts.
#[derive(Clone, Copy)]
struct At {
    value: usize,
    entry: bool,
    /// Whether a bare name is a field of `value`, as in a record's rule.
    fields: bool,
}

impl<'e> Sample<'e> {
    const RESULT: usize = usize::MAX;

    fn new(types: &'e Types, params: &'e [Param], ret: &'e Type) -> Self {
        Sample {
            types,
            params,
            ret,
            values: [None; 8],
            moved: false,
        }
    }

    /// Whether values are found that pass what `clauses` reads. It answers
    /// `false` for a clause it does not read, so `false` shows nothing.
    fn passes(&mut self, clauses: impl Fn(&mut Self) -> bool) -> bool {
        for _ in 0..16 {
            self.moved = false;
            if !clauses(self) {
                return false;
            }
            if !self.moved {
                return self.values.iter().flatten().all(|(r, v)| self.holds(r, *v));
            }
        }
        false
    }

    /// Whether `v` is a value of the type of `r`; of a field, whose type is
    /// not looked up, whether every integer type holds it, or every array has
    /// it for a length.
    fn holds(&self, r: &Read, v: i128) -> bool {
        let ty = match r.of {
            Self::RESULT => self.ret,
            k => &self.params[k].ty,
        };
        let (lo, hi) = match r.path {
            ["", _] => bounds(&resolved(ty, self.types)).unwrap_or((0, 1)),
            [f, ""] | [_, f] if is_length(f) => (0, 1 << 31),
            _ => (0, 128),
        };
        (lo..hi).contains(&v)
    }

    /// The parameters' clauses and the rules of their types.
    fn entered(&mut self, f: &'e Function) -> bool {
        f.params.iter().enumerate().all(|(k, p)| {
            let at = At {
                value: k,
                entry: true,
                fields: false,
            };
            p.clause.as_ref().is_none_or(|e| self.clause(e, at))
                && declared(self.types, &p.ty).is_none_or(|d| self.ruled(d, k))
        })
    }

    /// The result clause and the rule of the result's type.
    fn returned(&mut self, f: &'e Function) -> bool {
        let at = At {
            value: Self::RESULT,
            entry: false,
            fields: false,
        };
        f.ret_clause.as_ref().is_none_or(|e| self.clause(e, at))
            && declared(self.types, &f.ret).is_none_or(|d| self.ruled(d, Self::RESULT))
    }

    /// The rule of `d`, the type of name `k`.
    fn ruled(&mut self, d: &'e TypeDecl, k: usize) -> bool {
        let at = At {
            value: k,
            entry: true,
            fields: matches!(d.base, Type::Record(_)),
        };
        d.predicate.as_ref().is_none_or(|e| self.clause(e, at))
    }

    /// Moves the values until `e` holds, the first side of an `||`; `false`
    /// where it cannot. What states no comparison of integers is passed over,
    /// as [`Facts`] passes it over.
    fn clause(&mut self, e: &'e Expr, at: At) -> bool {
        let Expr::Binary { op, lhs, rhs, .. } = e else {
            return !matches!(e, Expr::Unary { .. });
        };
        let other = |e: &Expr| matches!(e, Expr::Str(..) | Expr::Float(..) | Expr::Bool(..));
        let by = match op {
            _ if other(lhs) || other(rhs) => return true,
            BinOp::And => return self.clause(lhs, at) && self.clause(rhs, at),
            BinOp::Or => return self.clause(lhs, at),
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::Eq => {
                let (Some(l), Some(r)) = (self.sum(lhs, at), self.sum(rhs, at)) else {
                    return false;
                };
                // How much `lhs` has to rise, or to fall where negative.
                match op {
                    BinOp::Lt => (r - 1 - l).min(0),
                    BinOp::LtEq => (r - l).min(0),
                    BinOp::Gt => (r + 1 - l).max(0),
                    BinOp::GtEq => (r - l).max(0),
                    _ => r - l,
                }
            }
            _ => return true,
        };
        if by == 0 {
            return true;
        }
        self.moved = true;
        // A value rises rather than falls, since a length does not fall
        // below zero.
        match by > 0 {
            true => self.shift(lhs, by, at) || self.shift(rhs, -by, at),
            false => self.shift(rhs, -by, at) || self.shift(lhs, by, at),
        }
    }

    /// The value of the sum `e`.
    fn sum(&mut self, e: &'e Expr, at: At) -> Option<i128> {
        match e {
            // A `UInt64` literal past `Int64` is held as the `Int64` of its bits.
            Expr::Int(n, _) => Some(i128::from(*n as u64)),
            Expr::Byte(b, _) => Some(i128::from(*b)),
            Expr::Unary {
                op: UnOp::Neg,
                expr,
                ..
            } => self.sum(expr, at)?.checked_neg(),
            Expr::Binary { op, lhs, rhs, .. } => {
                let (l, r) = (self.sum(lhs, at)?, self.sum(rhs, at)?);
                match op {
                    BinOp::Add => l.checked_add(r),
                    BinOp::Sub => l.checked_sub(r),
                    BinOp::Mul => l.checked_mul(r),
                    _ => None,
                }
            }
            _ => {
                let r = self.read(e, at)?;
                Some(*self.value(r)?)
            }
        }
    }

    /// Moves one integer that the sum `e` reads so that `e` moves by at least
    /// `by`, away from zero; `false` where none can.
    fn shift(&mut self, e: &'e Expr, by: i128, at: At) -> bool {
        match e {
            Expr::Binary { op, lhs, rhs, .. } => match op {
                BinOp::Add => self.shift(lhs, by, at) || self.shift(rhs, by, at),
                BinOp::Sub => self.shift(lhs, by, at) || self.shift(rhs, -by, at),
                _ => false,
            },
            Expr::Int(..) | Expr::Byte(..) | Expr::Unary { .. } => false,
            _ => match self.read(e, at).and_then(|r| self.value(r)) {
                Some(v) => {
                    *v += by;
                    true
                }
                None => false,
            },
        }
    }

    /// The value held for `r`, 0 where it is new; `None` past the last place.
    fn value(&mut self, r: Read<'e>) -> Option<&mut i128> {
        let same = |v: &&mut Option<(Read, i128)>| v.is_none_or(|(x, _)| x == r);
        let place = self.values.iter_mut().find(same)?;
        Some(&mut place.get_or_insert((r, 0)).1)
    }

    /// The integer `e` reads; `None` for any other expression.
    fn read(&self, e: &'e Expr, at: At) -> Option<Read<'e>> {
        match e {
            Expr::Call { name, args, .. } if name == check::OLD && args.len() == 1 => {
                let r = self.read(&args[0], at)?;
                Some(Read { old: true, ..r })
            }
            Expr::Var { name, .. } => {
                let of = match name == "value" || at.fields {
                    true => at.value,
                    false => self.params.iter().position(|p| p.name == name.as_str())?,
                };
                let field = if at.fields && name != "value" {
                    name
                } else {
                    ""
                };
                let modify =
                    (self.params.get(of)).is_some_and(|p| p.capability != Capability::Read);
                Some(Read {
                    of,
                    old: at.entry && modify,
                    path: [field, ""],
                })
            }
            Expr::Field { expr, field, .. } => {
                let r = self.read(expr, at)?;
                let path = match r.path {
                    ["", _] => [field.as_str(), ""],
                    [a, ""] => [a, field],
                    _ => return None,
                };
                Some(Read { path, ..r })
            }
            _ => None,
        }
    }
}

fn name_of(k: usize) -> Name {
    Name(k as u32)
}

/// The declaration of the type `ty` names, with its rule.
fn declared<'t>(types: &'t Types, ty: &Type) -> Option<&'t TypeDecl> {
    match ty {
        Type::Named(n) => types.get(n.as_str()).filter(|d| d.predicate.is_some()),
        _ => None,
    }
}

/// Whether `.length` of a value of type `ty` is a length, not a field a
/// record declares by that name.
fn of_length(types: &Types, ty: &Type) -> bool {
    record_fields(ty, types).is_none()
}

/// What a search that found a contradiction reports.
struct Clash {
    /// The comparisons that never hold together, as a sentence.
    why: String,
    /// The last clause among them, by the number [`Facts::atom`] was given;
    /// `None` where each is a type's.
    last: Option<usize>,
}

/// The comparisons a declaration's clauses state, as facts over the operands
/// they read.
#[derive(Clone, Default)]
struct Facts {
    /// The operands met, each the variable of its position.
    vars: Vec<Operand>,
    facts: Vec<Poly>,
    /// The position in `said` of the comparison fact `i` is of; `None` for a
    /// bound of an operand's type.
    of: Vec<Option<usize>>,
    said: Vec<(String, Option<usize>)>,
}

impl Facts {
    /// Adds the comparisons of the rule of `d`, the type of name `k`, which
    /// is spelled `name`.
    fn rule(&mut self, program: &Program, types: &Types, d: &TypeDecl, k: usize, name: &str) {
        let Some(e) = &d.predicate else { return };
        let record = matches!(d.base, Type::Record(_));
        let atoms = match record {
            true => check::record_atoms(d, types, &program.orders),
            // `value_atoms` reads the rule as an integer's.
            false if bounds(&resolved(&d.base, types)).is_some() => {
                check::value_atoms(e, types, &program.orders)
            }
            false => return,
        };
        for a in atoms.unwrap_or_default() {
            let Some(a) = a.with(&|_| Some(Val::Name(name_of(k)))) else {
                continue;
            };
            let said = a.said(&|_| name.to_string());
            self.atom(&a, &|_| !record, said, None);
        }
    }

    /// Adds the comparison `a`, spelled `said`, of clause `clause`. Where
    /// `length(k)`, `.length` of name `k` is a length. A comparison outside
    /// the search's reach adds nothing.
    fn atom(
        &mut self,
        a: &Atom,
        length: &dyn Fn(usize) -> bool,
        said: String,
        clause: Option<usize>,
    ) {
        let (Some(l), Some(r)) = (self.side(&a.l, a, length), self.side(&a.r, a, length)) else {
            return;
        };
        let Some(facts) = compared(a.op, &l, &r) else {
            return;
        };
        self.of
            .resize(self.of.len() + facts.len(), Some(self.said.len()));
        self.facts.extend(facts);
        self.said.push((said, clause));
    }

    /// The sum of side `s` of `a`, each operand new to the facts added with
    /// its type's bounds.
    fn side(&mut self, s: &Side, a: &Atom, length: &dyn Fn(usize) -> bool) -> Option<Poly> {
        s.terms().try_fold(Poly::constant(0), |sum, (k, o)| {
            let k = i128::from(*k);
            let n = match (&o.of, &o.part) {
                (Val::Lit(Lit::Int(v)), None) => {
                    return Some(sum.shift(k * lit_in(*v, window(&a.ty))));
                }
                (Val::Name(n), _) => n.index(),
                _ => return None,
            };
            let at = (self.vars.iter().position(|x| x == o)).unwrap_or_else(|| {
                let at = self.vars.len();
                self.vars.push(o.clone());
                let whole = |p: &str| p.contains('.') || length(n);
                let measured =
                    |p: &String| is_length(p.rsplit('.').next().unwrap_or(p)) && whole(p);
                let low = o.part.as_ref().is_some_and(measured).then_some(0);
                if let Some((lo, hi)) = bounds(&a.ty) {
                    let lo = low.unwrap_or(lo);
                    self.facts.push(Poly::var(at, 1).shift(-lo));
                    self.facts.push(Poly::var(at, -1).shift(hi - 1));
                    self.of.extend([None, None]);
                }
                at
            });
            Some(sum.plus(&Poly::var(at, k), 1))
        })
    }

    /// The comparisons that contradict each other, where a certificate shows
    /// some do.
    fn clash(&self) -> Option<Clash> {
        if self.said.is_empty() {
            return None;
        }
        let (_, uses) = scaled(&self.facts, &Poly::constant(-1), Reach::Linear)?;
        let mut at: Vec<usize> = (uses.iter().flat_map(|(_, ps)| ps))
            .filter_map(|&p| self.of[p])
            .collect();
        at.sort_unstable();
        at.dedup();
        let (last, first) = at.split_last()?;
        let said = |i: &usize| format!("`{}`", self.said[*i].0);
        let why = match first {
            [] => format!("{} never holds", said(last)),
            first => {
                let first: Vec<String> = first.iter().map(said).collect();
                format!(
                    "{} and {} never hold together",
                    first.join(", "),
                    said(last)
                )
            }
        };
        let last = at.iter().filter_map(|i| self.said[*i].1).max();
        Some(Clash { why, last })
    }
}
