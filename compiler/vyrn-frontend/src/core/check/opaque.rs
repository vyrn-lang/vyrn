//! Atoms no arithmetic reads: a call of a predicate, and what it implies of a variant or a key.

use super::*;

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
    pub(super) fn said(&self, name: &dyn Fn(Name) -> String) -> String {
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
pub(super) fn answer(of: Of, e: &Expr, decls: &dyn Decls) -> Option<(Answer, Vec<String>)> {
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
pub(super) fn variant_premise(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
) -> Option<(Opaque, Vec<String>)> {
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
pub(super) fn bind_payload(e: &Expr, c: &str, ys: &[String]) -> Expr {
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
pub(super) fn bind_held(e: &Expr, c: &str, ys: &[String]) -> Option<Expr> {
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
pub(super) fn payload_name(i: i64, n: i64) -> String {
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
pub(super) fn spelled_clause(e: &Expr) -> String {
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
    /// gives, and each constant its number. One that has no number there, `8 / N`
    /// where `N` is 0, or is no `Int64`, makes a comparison that never holds.
    pub fn instance(&mut self, subst: &std::collections::HashMap<String, crate::ast::Bound>) {
        if self.ty.open_int().is_some() {
            self.ty = crate::types::substitute(&self.ty, subst);
        }
        for (_, o) in self.l.terms_mut().chain(self.r.terms_mut()) {
            if let Val::Lit(l) = &mut o.of {
                l.closed(subst);
            }
        }
        let numberless =
            |o: &Operand| matches!(&o.of, Val::Lit(Lit::Const(n)) if !n.mentions_param());
        if (self.l.terms().chain(self.r.terms())).any(|(_, o)| numberless(o)) {
            let zero = || Side::sum((1, Operand::of(Val::Lit(Lit::Int(0)))), []);
            (self.l, self.op, self.r) = (zero(), BinOp::Lt, zero());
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
pub(super) fn carry(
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
pub(super) fn frame(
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

/// `all(k in 0..len, k != skip ==> xs[from + k] == ys[k])`, where `xs` is
/// name `x` and `ys` name `y`; without `k != skip ==>` where no `skip` is
/// given.
pub(super) fn windows(
    x: usize,
    from: Option<Side>,
    y: usize,
    len: Side,
    skip: Option<Side>,
) -> Opaque {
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
pub(super) fn same_window(x: usize, from: Option<Side>, y: usize) -> Opaque {
    windows(x, from, y, length(y), None)
}

/// `all(k in 0..xs.length, k != i ==> xs[k] == old(xs)[k])`, where `xs` is
/// name `x`, `old(xs)` name `old` and `i` name `i`.
pub(super) fn kept(x: usize, old: usize, i: usize) -> Opaque {
    windows(x, None, old, length(x), Some(one(i)))
}

/// The operand of [`Ensures`]' name `j`, or of its `part`.
pub(super) fn named(j: usize, part: Option<&str>) -> Operand {
    Operand {
        of: Val::Name(Name(j as u32)),
        part: part.map(str::to_string),
    }
}

/// The side that is name `j` alone.
pub(super) fn one(j: usize) -> Side {
    Side::one(named(j, None))
}

/// The side that is the length of name `j`.
pub(super) fn length(j: usize) -> Side {
    Side::one(named(j, Some(crate::prelude::LENGTH)))
}

/// `l == r` as an opaque atom.
pub(super) fn eq(l: Term, r: Term) -> Opaque {
    Opaque {
        neg: false,
        head: Head::Compare(BinOp::Eq),
        args: vec![l, r],
    }
}

/// Whether `e` is `p ==> q`.
pub(super) fn implies(e: &Expr) -> bool {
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
pub(super) fn names_eq(e: &Expr) -> bool {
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
pub(super) fn same(of: Of, e: &Expr, neg: bool, decls: &dyn Decls) -> Option<Opaque> {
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
