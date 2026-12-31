//! What a statement is built of: sums, families of types, and the constructors that tell two terms apart.

use super::*;

/// A linear sum over atoms: a coefficient per atom and a constant.
#[derive(Clone)]
pub(super) struct Sum(pub(super) omega::Row);

/// How a split reads the indices of the type it splits on.
pub(super) struct Family {
    /// The locals that are indices, each a rule's own in its case.
    pub(super) open: Vec<ExprId>,
    /// The hypotheses that read one.
    pub(super) moved: Vec<(String, ExprId)>,
    /// For each index that is no local of its own, that it equals itself.
    pub(super) fixed: Vec<ExprId>,
    pub(super) motive: ExprId,
}

impl Sum {
    pub(super) fn constant(c: i128) -> Sum {
        Sum(omega::Row { ts: Vec::new(), c })
    }

    pub(super) fn atom(i: usize) -> Sum {
        let mut ts = vec![0; i + 1];
        ts[i] = 1;
        Sum(omega::Row { ts, c: 0 })
    }

    /// `None` where a coefficient leaves `i128`.
    pub(super) fn plus(&self, o: &Sum) -> Option<Sum> {
        let n = self.0.ts.len().max(o.0.ts.len());
        let at = |r: &omega::Row, i: usize| r.ts.get(i).copied().unwrap_or(0);
        let ts = (0..n).map(|i| at(&self.0, i).checked_add(at(&o.0, i)));
        Some(Sum(omega::Row {
            ts: ts.collect::<Option<_>>()?,
            c: self.0.c.checked_add(o.0.c)?,
        }))
    }

    /// `None` where a coefficient leaves `i128`.
    pub(super) fn times(&self, k: i128) -> Option<Sum> {
        let ts = self.0.ts.iter().map(|t| t.checked_mul(k));
        Some(Sum(omega::Row {
            ts: ts.collect::<Option<_>>()?,
            c: self.0.c.checked_mul(k)?,
        }))
    }

    /// `self - o` as a row; `None` where a coefficient leaves `i128`.
    pub(super) fn minus(&self, o: &Sum) -> Option<omega::Row> {
        Some(self.plus(&o.times(-1)?)?.0)
    }
}

/// `@Eq.{u} ty a b` as `(u, ty, a, b)`.
pub fn eq_sides(s: &mut Session, e: ExprId) -> Option<(LevelId, ExprId, ExprId, ExprId)> {
    let eq = s.env().eq();
    let st = s.store();
    let (head, args) = st.spine(e);
    let (n, ls) = st.head_const(head)?;
    match (&args[..], st.levels(ls)) {
        (&[ty, a, b], &[u]) if n == eq => Some((u, ty, a, b)),
        _ => None,
    }
}

/// The function `e` applies, read without allocating.
pub(super) fn bare_head(st: &vyrn_logic::Store, mut e: ExprId) -> ExprId {
    while let Expr::App(f, _) = st.node(e) {
        e = f;
    }
    e
}

/// The two sides of `e` where it is an equation, read without allocating.
pub(super) fn eq_parts(st: &vyrn_logic::Store, eq: Name, e: ExprId) -> Option<(ExprId, ExprId)> {
    let Expr::App(l, b) = st.node(e) else {
        return None;
    };
    let Expr::App(l, a) = st.node(l) else {
        return None;
    };
    let Expr::App(h, _) = st.node(l) else {
        return None;
    };
    matches!(st.node(h), Expr::Const(n, _) if n == eq).then_some((a, b))
}

/// A value as its constructor writes it: a literal, or a constructor's
/// application. Read without allocating or reducing.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Written {
    /// A `Nat` literal: `Succ` of the one below where true, else `Zero`.
    Lit(bool),
    Ctor(Name),
}

pub(super) fn written_ctor(env: &vyrn_logic::Env, e: ExprId) -> Option<Written> {
    let st = &env.store;
    if let Expr::Nat(i) = st.node(e) {
        return Some(Written::Lit(st.nat_value(i).bits() != 0));
    }
    match st.node(bare_head(st, e)) {
        Expr::Const(n, _) => matches!(env.get(n).map(|c| &c.kind), Some(Kind::Ctor { .. }))
            .then_some(Written::Ctor(n)),
        _ => None,
    }
}

/// Whether two written values may be of one constructor: a literal and a
/// constructor's application are compared by a reduction later.
pub(super) fn may_match(a: Written, b: Written) -> bool {
    match (a, b) {
        (Written::Ctor(c), Written::Ctor(d)) => c == d,
        (Written::Lit(x), Written::Lit(y)) => x == y,
        _ => true,
    }
}

/// Whether two written values of one constructor differ in a field, at any
/// depth. Read without allocating or reducing: two closed values not
/// written as constructors' may differ. A literal is read one successor at
/// a time, so two past `NEAR` are not told apart here.
pub(super) fn apart(env: &vyrn_logic::Env, a: ExprId, b: ExprId) -> bool {
    const NEAR: u64 = 64;
    let st = &env.store;
    if a == b {
        return false;
    }
    if let (Expr::Nat(i), Expr::Nat(j)) = (st.node(a), st.node(b)) {
        return st.nat_value(i).min(st.nat_value(j)) <= &NEAR.into();
    }
    match (written_ctor(env, a), written_ctor(env, b)) {
        (Some(c), Some(d)) if c != d => return true,
        (Some(_), Some(_)) => {}
        _ => return !st.has_fvar(a) && !st.has_fvar(b),
    }
    let (mut a, mut b) = (a, b);
    while let (Expr::App(f, x), Expr::App(g, y)) = (st.node(a), st.node(b)) {
        if apart(env, x, y) {
            return true;
        }
        (a, b) = (f, g);
    }
    false
}

/// Whether two written values may be of different constructors.
pub(super) fn may_differ(a: Written, b: Written) -> bool {
    match (a, b) {
        (Written::Ctor(c), Written::Ctor(d)) => c != d,
        (Written::Lit(x), Written::Lit(y)) => x != y,
        _ => true,
    }
}

/// The `N` arguments of `e` where it is the constant `head` applied to
/// exactly `N`, read without allocating.
pub(super) fn applied<const N: usize>(
    st: &vyrn_logic::Store,
    e: ExprId,
    head: Name,
) -> Option<[ExprId; N]> {
    let mut args = [e; N];
    let mut f = e;
    for i in (0..N).rev() {
        let Expr::App(g, a) = st.node(f) else {
            return None;
        };
        args[i] = a;
        f = g;
    }
    matches!(st.node(f), Expr::Const(n, _) if n == head).then_some(args)
}
