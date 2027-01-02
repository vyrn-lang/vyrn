//! A function's clauses as the rows check them: requirements, guarantees, promises and invariants.

use super::*;
use crate::ast::Rules;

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
    /// `decreases m`: the measure `m`, an `Int64` sum that is at least zero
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
    /// scope it reads and their types ([`Atom::with`]). The conjunct
    /// [`DECREASES`] is the measure. The error is the rule the checker
    /// refuses the clause with.
    pub fn of(
        e: &Rules,
        line: usize,
        end: usize,
        names: &[(String, Type)],
        proof: bool,
        decls: &dyn Decls,
        orders: &crate::order::Names,
    ) -> Result<Invariant, crate::rules::Rule> {
        let of = Of::Loop { line, names, proof };
        let mut parts = Vec::new();
        for rule in e.each() {
            let at = parts.len();
            let mut split_up = Vec::new();
            split(rule.holds, &mut split_up);
            parts.extend(split_up.into_iter().map(|p| (None, p)));
            parts[at].0 = rule.name;
        }
        let (mut atoms, mut rest, mut measure) = (Vec::new(), Rest::of(orders), None);
        let mut says = Vec::new();
        for (name, p) in parts {
            let m = match p {
                Expr::Call { name, args, .. } if name == DECREASES => args,
                _ => {
                    conjuncts(of, p, decls, &mut atoms, &mut rest)?;
                    says.push(named(name, spelled(p)));
                    continue;
                }
            };
            let [m] = m.as_slice() else {
                return Err(rule!(MeasureForm, line));
            };
            let (mut terms, mut ty) = (None, None);
            side(of, m, 1, decls, &mut terms, &mut ty).map_err(|_| rule!(MeasureForm, line))?;
            let (Some(terms), None | Some(Type::Int)) = (terms, ty) else {
                return Err(rule!(MeasureForm, line));
            };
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

/// The rules as [`spelled`] writes each, with their names, joined by `&&`.
pub fn spelled_rules(rules: &Rules) -> String {
    let each = rules.each().into_iter();
    match rules.names().next() {
        None => spelled(rules),
        Some(_) => {
            let said: Vec<_> = each.map(|r| named(r.name, spelled(r.holds))).collect();
            said.join(" && ")
        }
    }
}

/// The rule `says` after the name it has, if it has one: `adult: value >= 18`.
fn named(name: Option<&str>, says: String) -> String {
    match name {
        Some(name) => format!("{name}: {says}"),
        None => says,
    }
}

/// `e` in source form, for the operators of a clause.
pub fn spelled(e: &Expr) -> String {
    let mut out = String::new();
    spell(e, &mut out);
    out
}

/// Writes [`spelled`] of `e` to `out`, which holds every part of a clause, so none is copied.
fn spell(e: &Expr, out: &mut String) {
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
    let wrapped = |x: &Expr, wrap: bool, out: &mut String| {
        if wrap {
            out.push('(');
        }
        spell(x, out);
        if wrap {
            out.push(')');
        }
    };
    let list = |args: &[Expr], out: &mut String| {
        out.push('(');
        for (i, a) in args.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            spell(a, out);
        }
        out.push(')');
    };
    match e {
        Expr::Var { name, .. } => out.push_str(name),
        Expr::Field { expr, field, .. } => {
            spell(expr, out);
            out.push('.');
            out.push_str(field);
        }
        Expr::Int(n, _) => put(out, format_args!("{n}")),
        Expr::Unary {
            op: op @ (UnOp::Neg | UnOp::Not),
            expr,
            ..
        } => {
            out.push(if *op == UnOp::Neg { '-' } else { '!' });
            wrapped(expr, rank(expr) != 6, out);
        }
        Expr::Call { name, args, .. } if name == AT && args.len() == 2 => {
            spell(&args[0], out);
            out.push('[');
            spell(&args[1], out);
            out.push(']');
        }
        Expr::Call { name, args, .. } if name == PAYLOAD => match args.as_slice() {
            [_, _, Expr::Int(i, _), Expr::Int(n, _)] => out.push_str(&payload_name(*i, *n)),
            _ => out.push('y'),
        },
        Expr::Call {
            name,
            type_args,
            args,
            ..
        } => {
            let method = crate::prelude::method_surface(name);
            if let (true, [on, rest @ ..]) = (method != name, args.as_slice()) {
                spell(on, out);
                out.push('.');
                out.push_str(method);
                return list(rest, out);
            }
            out.push_str(written(name));
            for (i, t) in type_args.iter().enumerate() {
                let before = if i == 0 { "<" } else { ", " };
                put(out, format_args!("{before}{t}"));
            }
            if !type_args.is_empty() {
                out.push('>');
            }
            list(args, out);
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let at = rank(e);
            let wrap = |x: &Expr, tight: bool| rank(x) < at || (tight && rank(x) == at);
            // `p ==> q ==> r` is `p ==> (q ==> r)`, so a premise that is an
            // implication keeps its parentheses.
            let implies = |e: &Expr| {
                matches!(
                    e,
                    Expr::Binary {
                        op: BinOp::Implies,
                        ..
                    }
                )
            };
            wrapped(lhs, wrap(lhs, implies(e) && implies(lhs)), out);
            put(out, format_args!(" {} ", crate::parser::binop_text(*op)));
            wrapped(rhs, wrap(rhs, true), out);
        }
        Expr::Forall { var, ty, body, .. } => {
            put(out, format_args!("forall {var}: {ty}, "));
            spell(body, out);
        }
        Expr::Bounded {
            any,
            var,
            lo,
            hi,
            body,
            ..
        } => {
            let word = if *any { "any" } else { "all" };
            put(out, format_args!("{word}({var} in "));
            spell(lo, out);
            out.push_str("..");
            spell(hi, out);
            out.push_str(", ");
            spell(body, out);
            out.push(')');
        }
        _ => out.push_str(".."),
    }
}

/// Writes `text` to `out`, which takes any text.
fn put(out: &mut String, text: std::fmt::Arguments<'_>) {
    let _ = std::fmt::Write::write_fmt(out, text);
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

/// The facts the clause `e` of `of` states, each of an array of its order's
/// element type.
pub(super) fn facts(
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
    pub(super) fn span(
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
