//! Conditions as atoms: sums, products, windows over an array, and `old`.

use super::*;

/// Whose `where` clause: parameter `k`'s of `f`, whose `value` is
/// `Name(k)`; the result's of `f`, whose `value` is `Name(0)` and whose
/// parameter `k` is `Name(k + 1)`; or the `let` of `name`'s, of type `ty`,
/// in a body whose type parameters `bounds` bounds, whose `value` is
/// `Name(0)` and whose `names[j]` is `Name(j + 1)`; or the invariant of the `while` on `line`, whose names are
/// `Name(j)` for `names[j]`.
#[derive(Clone, Copy)]
pub(super) enum Of<'f> {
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
    pub(super) fn form(self) -> crate::rules::Rule {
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
    pub(super) fn subject(self) -> &'f Type {
        match self {
            Of::Param(f, k) => &f.params[k].ty,
            Of::Result(f) => &f.ret,
            Of::Let { ty, .. } => ty,
            Of::Loop { .. } => &Type::Unit,
        }
    }

    /// The bounds of the type parameters the clause may name.
    pub(super) fn bounds(self) -> Option<&'f Bounds> {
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
pub(super) struct Rest<'o> {
    pub(super) facts: Vec<(Word, Type)>,
    pub(super) opaque: Vec<Stated>,
    pub(super) products: Vec<Product>,
    pub(super) payload: Vec<Atom>,
    pub(super) guarded: Vec<(Vec<Atom>, Vec<Atom>)>,
    pub(super) bounded: Vec<Bounded>,
    pub(super) implied: Vec<Implied>,
    pub(super) frames: Vec<Frame>,
    pub(super) carries: Vec<Carry>,
    joined: bool,
    orders: &'o crate::order::Names,
}

impl<'o> Rest<'o> {
    pub(super) fn of(orders: &'o crate::order::Names) -> Rest<'o> {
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
pub(super) fn conjuncts(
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
pub(super) fn joins(of: Of, e: &Expr, neg: bool) -> bool {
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
pub(super) fn cases(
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
pub(super) fn form(of: Of, e: &Expr, orders: &crate::order::Names) -> crate::rules::Rule {
    match fact_under(e, orders) {
        Some(word) => rule!(FactConjunct, word = crate::rules::DeclName(&word.0)),
        None => of.form(),
    }
}

/// Appends to `out` the comparisons of `e`, a clause of `of` or a part of
/// one under `neg` that joins no cases, and the rest it states to `rest`.
pub(super) fn conj(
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
pub(super) const AT: &str = "@at";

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

/// The part of a container that stands for the items a walk of it meets: item
/// `i` of `m.nth()` is `m.nth(i)`. No field has such a name.
pub(super) const ITEMS: &str = "nth()";

/// A container, the index it is read at, and whether the read is of a walk.
type Read<'e> = (&'e Expr, &'e Expr, bool);

/// The parts of `all(k in 0..n, k != i ==> l == r)`, the guard `k != i`
/// (or `i != k`) optional, where `l` and `r` read an element each: `k`, `n`,
/// `i`, and the arrays and indices of `l` and `r`. Allocates nothing.
#[allow(clippy::type_complexity)]
fn window_parts(e: &Expr) -> Option<(&str, &Expr, Option<&Expr>, [Read<'_>; 2])> {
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
    let read = |x| {
        let at = element(x).map(|(xs, i)| (xs, i, false));
        at.or_else(|| walked(x).map(|(xs, i)| (xs, i, true)))
    };
    Some((var, hi, skip, [read(lhs)?, read(rhs)?]))
}

/// The container and the position of `x`, where it is a read of the item a
/// walk of the container meets there, `xs.nth(i)`.
fn walked(x: &Expr) -> Option<(&Expr, &Expr)> {
    let nth = crate::prelude::Role::Iterate.member(1);
    match x {
        Expr::Call { name, args, .. } if name == nth => match args.as_slice() {
            [xs, i] => Some((xs, i)),
            _ => None,
        },
        _ => None,
    }
}

/// The array and the index of `x`, where it is an element read `xs[i]`.
pub(super) fn element(x: &Expr) -> Option<(&Expr, &Expr)> {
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
/// neither, `ys.nth(k)` for the items a walk of `ys` meets ([`ITEMS`]), where
/// `xs` and `ys` are arrays of any element type, names or `old(..)` of one,
/// and `n`, `i` and `from` integer sums that do not read `k`. `None` where
/// `e` has no such shape.
pub(super) fn window(
    of: Of,
    e: &Expr,
    decls: &dyn Decls,
) -> Result<Option<Opaque>, crate::rules::Rule> {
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
    [l, r]: [Read; 2],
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
    let side_of = |(xs, i, walk): (&Expr, &Expr, bool)| {
        let mut xs = arr(xs)?;
        xs.part = walk.then(|| ITEMS.to_string());
        Ok::<_, crate::rules::Rule>((xs, offset(i)?))
    };
    let (mut a, mut b) = (side_of(l)?, side_of(r)?);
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
pub(super) fn is_opaque(e: &Expr, orders: &crate::order::Names) -> bool {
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
pub(super) fn opaque(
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
        } => {
            let given = match type_args.as_slice() {
                [] => orders.solve(name, args.iter().map(|a| named_type(of, a))),
                _ => None,
            };
            let given =
                given.unwrap_or_else(|| type_args.iter().cloned().map(Into::into).collect());
            (Head::Call(name.clone(), given), args.iter().collect())
        }
        Expr::Binary { op, lhs, rhs, .. } => (Head::Compare(*op), vec![&**lhs, &**rhs]),
        _ => return Ok(None),
    };
    let args = (args.into_iter())
        .map(|a| term(of, a, decls))
        .collect::<Result<_, _>>()?;
    Ok(Some(Opaque { neg, head, args }))
}

/// The type of `e`, a name of the clause `of` or `old(..)` of one.
fn named_type(of: Of, e: &Expr) -> Option<Type> {
    let (name, old) = match e {
        Expr::Var { name, .. } => (name, false),
        Expr::Call { name, args, .. } if name == OLD => match args.as_slice() {
            [Expr::Var { name, .. }] => (name, true),
            _ => return None,
        },
        _ => return None,
    };
    Some(sibling(of, name, old).ok()?.1.clone())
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
pub(super) fn negated(op: BinOp) -> BinOp {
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
pub(super) fn side(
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

/// The call a loop's `decreases m` is kept as, the last conjunct of its rules.
pub(crate) const DECREASES: &str = "@decreases";

/// The call a clause's word `name` stands for, in every clause of a function and of a
/// loop: a declared function of that name is not callable there.
pub fn word(name: &str) -> Option<&'static str> {
    [OLD].into_iter().find(|w| w[1..] == *name)
}
