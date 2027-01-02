//! The theorems the fact walk ([`crate::fact_flow`]) reads, found by their
//! shape alone: no rule names a predicate, an order or a function.
//!
//! An order predicate ([`vyrn_frontend::order::Names::pred`]) is a word of
//! the walk. A law is a proved function whose body is one step
//! ([`crate::core::law_step`]): a push onto, or a pop of, a `modify` array
//! parameter, or nothing at all over parameters it only reads. Its result
//! clause, read as implications ([`Implied`]), says what the step keeps. The
//! walk reads five shapes, each at the orders its type parameters stand for
//! ([`Order::bindings`]):
//!
//! - small: `xs.length <= 1 ==> p<X>(xs)`, no step: an array of at most one
//!   element holds `p`;
//! - extend: `p<X>(old(xs)) && r ==> p<X>(xs)` over `xs.push(v)`, `r` being
//!   `!before<X>(v, old(xs)[old(xs.length) - 1])` or
//!   `before<X>(old(xs)[old(xs.length) - 1], v)`: a push keeps `p` where
//!   the walk shows the last element not after, or before, the new one;
//! - prefix: `p<X>(old(xs)) ==> p<X>(xs)` over `xs.pop()`;
//! - adjacent: `p<X>(xs) && 1 <= k && k < xs.length ==> !before<X>(xs[k],
//!   xs[k - 1])` (or `before<X>(xs[k - 1], xs[k])`), no step: the element
//!   a pop takes is not before, or after, the new last;
//! - implies: `p<X>(xs) ==> q<Y>(xs)`, no step, `X` and `Y` orders of the
//!   law's type parameters.
//!
//! A law proves its clause from its body (`vcgen`), so a user's predicate
//! with the same laws gets the same facts as `std/sorting`'s.

use vyrn_frontend::hash::QuickMap;

use vyrn_frontend::ast::{BinOp, Program, Type};
use vyrn_frontend::core::check::{Head, Implied, Opaque, Operand, Side, Term};
use vyrn_frontend::core::{Lit, Step, Val};
use vyrn_frontend::order::Order;
use vyrn_frontend::types::Bound;

/// The laws of one program, by word: an index into [`Laws::words`].
#[derive(Debug, Default)]
pub(crate) struct Laws {
    /// The order predicates' linked names.
    pub(crate) words: Vec<String>,
    /// `before`'s linked name, the order primitive the laws speak in.
    before_name: Option<String>,
    small: Vec<(usize, Order)>,
    /// The word, its order, and whether the atom the push needs is strict.
    extend: Vec<(usize, Order, bool)>,
    prefix: Vec<(usize, Order)>,
    /// The word, its order, and whether the atom it gives is strict.
    adjacent: Vec<(usize, Order, bool)>,
    implies: Vec<((usize, Order), (usize, Order))>,
}

/// The order a type argument names: a type parameter's own order where it
/// names one.
fn order(b: &Bound) -> Option<Order> {
    match b {
        Bound::Type(Type::Order(o)) => Some((**o).clone()),
        Bound::Type(Type::Param(p)) => Some(Order::param(p)),
        _ => None,
    }
}

/// The name a term is alone.
fn alone(t: &Term) -> Option<usize> {
    let Term::Side(s) = t else { return None };
    whole(s)
}

/// The name a side is alone, no part of it.
fn whole(s: &Side) -> Option<usize> {
    match s.alone()? {
        Operand {
            of: Val::Name(n),
            part: None,
        } => Some(n.index()),
        _ => None,
    }
}

/// A side as a sum: each name's length by its factor, and a constant.
fn sum(s: &Side) -> Option<(QuickMap<(usize, bool), i64>, i64)> {
    let mut ts = QuickMap::default();
    let mut c = 0i64;
    for (f, o) in s.terms() {
        match (&o.of, o.part.as_deref()) {
            (Val::Lit(Lit::Int(k)), None) => c = c.checked_add(f.checked_mul(*k)?)?,
            (Val::Name(n), None) => *ts.entry((n.index(), false)).or_default() += f,
            (Val::Name(n), Some(vyrn_frontend::prelude::LENGTH)) => {
                *ts.entry((n.index(), true)).or_default() += f
            }
            _ => return None,
        }
    }
    ts.retain(|_, f| *f != 0);
    Some((ts, c))
}

/// A comparison `l op r` as `sum >= 0` over the integers.
fn at_least(a: &Opaque) -> Option<(QuickMap<(usize, bool), i64>, i64)> {
    let Head::Compare(op) = a.head else {
        return None;
    };
    let [Term::Side(l), Term::Side(r)] = a.args.as_slice() else {
        return None;
    };
    let (l, r) = (sum(l)?, sum(r)?);
    // `hi - lo + shift >= 0`.
    let (hi, lo, shift) = match (op, a.neg) {
        (BinOp::LtEq, false) | (BinOp::Gt, true) => (r, l, 0),
        (BinOp::Lt, false) | (BinOp::GtEq, true) => (r, l, -1),
        (BinOp::GtEq, false) | (BinOp::Lt, true) => (l, r, 0),
        (BinOp::Gt, false) | (BinOp::LtEq, true) => (l, r, -1),
        _ => return None,
    };
    let mut ts = hi.0;
    for (k, f) in lo.0 {
        *ts.entry(k).or_default() -= f;
    }
    ts.retain(|_, f| *f != 0);
    Some((ts, hi.1.checked_sub(lo.1)?.checked_add(shift)?))
}

/// `name[index]` where the index is `len(of) - back`, `of` the array.
fn last_but(t: &Term, arr: usize, len_of: usize, back: i64) -> bool {
    let Term::At(o, i) = t else { return false };
    let named = matches!(o, Operand { of: Val::Name(n), part: None } if n.index() == arr);
    let want: QuickMap<(usize, bool), i64> = [((len_of, true), 1)].into_iter().collect();
    named && sum(i).is_some_and(|(ts, c)| ts == want && c == -back)
}

/// `name[k - back]`.
fn at_k(t: &Term, arr: usize, k: usize, back: i64) -> bool {
    let Term::At(o, i) = t else { return false };
    let named = matches!(o, Operand { of: Val::Name(n), part: None } if n.index() == arr);
    let want: QuickMap<(usize, bool), i64> = [((k, false), 1)].into_iter().collect();
    named && sum(i).is_some_and(|(ts, c)| ts == want && c == -back)
}

impl Laws {
    /// The laws of `program`, each function's implications as `implied`
    /// gives them.
    pub(crate) fn of(program: &Program, implied: &dyn Fn(usize) -> Option<Vec<Implied>>) -> Laws {
        let words: Vec<String> = program.orders.preds().to_vec();
        let mut laws = Laws {
            words,
            before_name: (program.orders)
                .name(vyrn_frontend::order::Known::Before)
                .map(str::to_string),
            ..Laws::default()
        };
        for (i, f) in program.functions.iter().enumerate() {
            let Some(step) = crate::core::law_step(f) else {
                continue;
            };
            for imp in implied(i).unwrap_or_default() {
                laws.read(f.params.len(), step, &imp);
            }
        }
        laws
    }

    /// The word an atom calls, its order and its one argument's name.
    fn word(&self, a: &Opaque) -> Option<(usize, Order, usize)> {
        let Head::Call(n, ts) = &a.head else {
            return None;
        };
        let w = self.words.iter().position(|x| x == n)?;
        let ([t], [x], false) = (ts.as_slice(), a.args.as_slice(), a.neg) else {
            return None;
        };
        Some((w, order(t)?, alone(x)?))
    }

    /// `before<X>(l, r)` (`neg`: its negation): its order and terms.
    fn before<'t>(
        &self,
        a: &'t Opaque,
        before: Option<&str>,
    ) -> Option<(Order, &'t Term, &'t Term)> {
        let Head::Call(n, ts) = &a.head else {
            return None;
        };
        let ([t], [l, r]) = (ts.as_slice(), a.args.as_slice()) else {
            return None;
        };
        (Some(n.as_str()) == before).then_some(())?;
        Some((order(t)?, l, r))
    }

    fn read(&mut self, params: usize, step: Step, imp: &Implied) {
        let now = |k: usize| 1 + k;
        let old = |k: usize| 1 + params + k;
        let when: Vec<&Opaque> = imp.when.iter().map(|s| &s.atom).collect();
        let then: Vec<&Opaque> = imp.then.iter().map(|s| &s.atom).collect();
        let [t] = then.as_slice() else { return };
        // `before` is the order itself: the primitive every law speaks in.
        let before = self.before_name.clone();
        let before = before.as_deref();
        match step {
            Step::Push(a, v) => {
                let (Some((w, x, n)), [p, r]) = (self.word(t), when.as_slice()) else {
                    return;
                };
                let Some((w0, x0, n0)) = self.word(p) else {
                    return;
                };
                if (w0, &x0, n0, n) != (w, &x, old(a), now(a)) {
                    return;
                }
                let Some((y, l, h)) = self.before(r, before) else {
                    return;
                };
                if y != x {
                    return;
                }
                let last = |t: &Term| last_but(t, old(a), old(a), 1);
                let val = |t: &Term| alone(t) == Some(now(v));
                match r.neg {
                    true if val(l) && last(h) => self.extend.push((w, x, false)),
                    false if last(l) && val(h) => self.extend.push((w, x, true)),
                    _ => {}
                }
            }
            Step::Pop(a) => {
                let (Some((w, x, n)), [p]) = (self.word(t), when.as_slice()) else {
                    return;
                };
                if self.word(p) == Some((w, x.clone(), old(a))) && n == now(a) {
                    self.prefix.push((w, x));
                }
            }
            Step::Hold => {
                if let Some((w, x, n)) = self.word(t) {
                    match when.as_slice() {
                        // `xs.length <= 1`: `1 - len >= 0`.
                        [c] if self.word(c).is_none() => {
                            let want: QuickMap<(usize, bool), i64> =
                                [((n, true), -1)].into_iter().collect();
                            if at_least(c) == Some((want, 1)) {
                                self.small.push((w, x));
                            }
                        }
                        [p] => {
                            if let Some((w0, x0, n0)) = self.word(p) {
                                if n0 == n {
                                    self.implies.push(((w0, x0), (w, x)));
                                }
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                // adjacent: `p<X>(xs) && 1 <= k && k < xs.length ==> ..`.
                let Some((y, l, h)) = self.before(t, before) else {
                    return;
                };
                let mut word = None;
                let mut bounds = Vec::new();
                for c in &when {
                    match self.word(c) {
                        Some(f) if word.is_none() => word = Some(f),
                        Some(_) => return,
                        None => bounds.push(at_least(c)),
                    }
                }
                let Some((w, x, xs)) = word else { return };
                if y != x || bounds.len() != 2 {
                    return;
                }
                let Some(k) = (0..params)
                    .map(now)
                    .find(|&k| k != xs && (at_k(l, xs, k, 0) || at_k(l, xs, k, 1)))
                else {
                    return;
                };
                let lo: QuickMap<(usize, bool), i64> = [((k, false), 1)].into_iter().collect();
                let hi: QuickMap<(usize, bool), i64> =
                    [((xs, true), 1), ((k, false), -1)].into_iter().collect();
                let has = |ts: &QuickMap<(usize, bool), i64>, c: i64| {
                    bounds.contains(&Some((ts.clone(), c)))
                };
                if !(has(&lo, -1) && has(&hi, -1)) {
                    return;
                }
                match t.neg {
                    true if at_k(l, xs, k, 0) && at_k(h, xs, k, 1) => {
                        self.adjacent.push((w, x, false))
                    }
                    false if at_k(l, xs, k, 1) && at_k(h, xs, k, 0) => {
                        self.adjacent.push((w, x, true))
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether an array of at most one element holds `w` at `o`.
    pub(crate) fn small(&self, w: usize, o: &Order) -> bool {
        (self.small.iter()).any(|(v, x)| *v == w && !x.bindings(o, &[]).is_empty())
    }

    /// Whether a pop keeps `w` at `o`.
    pub(crate) fn prefix(&self, w: usize, o: &Order) -> bool {
        (self.prefix.iter()).any(|(v, x)| *v == w && !x.bindings(o, &[]).is_empty())
    }

    /// The atoms, strict or not, that let a push keep `w` at `o`.
    pub(crate) fn extend(&self, w: usize, o: &Order) -> Vec<bool> {
        (self.extend.iter())
            .filter(|(v, x, _)| *v == w && !x.bindings(o, &[]).is_empty())
            .map(|(_, _, s)| *s)
            .collect()
    }

    /// The atoms, strict or not, a pop of an array holding `w` at `o` gives
    /// of the element it takes and the new last.
    pub(crate) fn adjacent(&self, w: usize, o: &Order) -> Vec<bool> {
        (self.adjacent.iter())
            .filter(|(v, x, _)| *v == w && !x.bindings(o, &[]).is_empty())
            .map(|(_, _, s)| *s)
            .collect()
    }

    /// Whether an array holding `w` at `o` holds `want` at `wo`, by at most
    /// `depth` implications.
    pub(crate) fn derives(
        &self,
        w: usize,
        o: &Order,
        want: usize,
        wo: &Order,
        depth: usize,
    ) -> bool {
        self.path(w, o, want, wo, depth).is_some()
    }

    /// The facts a chain of at most `depth` implications passes through from
    /// `w` at `o` to `want` at `wo`, both ends included: each two in a row
    /// are an instance of one law of [`Laws::implies`].
    pub(crate) fn path(
        &self,
        w: usize,
        o: &Order,
        want: usize,
        wo: &Order,
        depth: usize,
    ) -> Option<Vec<(usize, Order)>> {
        if w == want && o == wo {
            return Some(vec![(w, o.clone())]);
        }
        if depth == 0 {
            return None;
        }
        let at = |p: &Order, b: &[(Type, Order)]| -> Option<Order> {
            let full = p.params().iter().all(|t| b.iter().any(|(u, _)| u == t));
            let t = p.instance(&|t| match b.iter().find(|(u, _)| u == t) {
                Some((_, o)) => Type::Order(Box::new(o.clone())),
                None => t.clone(),
            })?;
            match (full, t) {
                (true, Type::Order(o)) => Some(*o),
                (true, Type::Param(p)) => Some(Order::param(&p)),
                _ => None,
            }
        };
        for ((v, x), (u, y)) in &self.implies {
            // Forward from what holds.
            if *v == w {
                for b in x.bindings(o, &[]) {
                    match at(y, &b) {
                        Some(next) => {
                            if let Some(mut rest) = self.path(*u, &next, want, wo, depth - 1) {
                                rest.insert(0, (w, o.clone()));
                                return Some(rest);
                            }
                        }
                        // A parameter only the conclusion names stands for
                        // any order: the conclusion matches what is wanted.
                        None => {
                            if *u == want && !y.bindings(wo, &b).is_empty() {
                                return Some(vec![(w, o.clone()), (want, wo.clone())]);
                            }
                        }
                    }
                }
            }
            // Backward from what is wanted.
            if *u == want {
                for b in y.bindings(wo, &[]) {
                    if let Some(prev) = at(x, &b) {
                        if let Some(mut first) = self.path(w, o, *v, &prev, depth - 1) {
                            first.push((want, wo.clone()));
                            return Some(first);
                        }
                    }
                }
            }
        }
        None
    }
}
