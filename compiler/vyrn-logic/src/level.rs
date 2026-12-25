//! The order on universe levels, decided for every assignment of the parameters.
//!
//! `leq(a, b)` holds when `a <= b` under every map from parameters to
//! naturals. Without `imax` a level is a maximum of `p + k` and constants,
//! and the order compares those terms. An `imax a b` is `0` where `b` is `0`
//! and `max a b` elsewhere, so the procedure splits on a parameter `p` that
//! can make some `imax` right side zero: once with `p := 0`, once with
//! `p := p + 1`. Each split removes `p` from every position where it can be
//! zero, so the splits end. Lean's kernel decides a sound subset of this
//! order; this procedure is complete.

use crate::expr::{Level, LevelId, Name, Store};

#[derive(Clone, PartialEq, Eq)]
enum L {
    Zero,
    Succ(Box<L>),
    Max(Box<L>, Box<L>),
    IMax(Box<L>, Box<L>),
    Param(Name),
}

impl Store {
    fn tree(&self, l: LevelId) -> L {
        match self.level_node(l) {
            Level::Zero => L::Zero,
            Level::Succ(a) => L::Succ(Box::new(self.tree(a))),
            Level::Max(a, b) => L::Max(Box::new(self.tree(a)), Box::new(self.tree(b))),
            Level::IMax(a, b) => L::IMax(Box::new(self.tree(a)), Box::new(self.tree(b))),
            Level::Param(n) => L::Param(n),
        }
    }
    /// Decides `a <= b` for every assignment of the parameters.
    pub fn level_leq(&self, a: LevelId, b: LevelId) -> bool {
        a == b || leq(&self.tree(a), &self.tree(b))
    }
    /// Decides `a == b` for every assignment of the parameters.
    pub fn level_eq(&self, a: LevelId, b: LevelId) -> bool {
        if a == b {
            return true;
        }
        let (ta, tb) = (self.tree(a), self.tree(b));
        leq(&ta, &tb) && leq(&tb, &ta)
    }
    /// Whether `l` is `0` for every assignment.
    pub fn level_is_zero(&self, l: LevelId) -> bool {
        leq(&self.tree(l), &L::Zero)
    }
    /// Whether `l` is above `0` for every assignment.
    pub fn level_never_zero(&self, l: LevelId) -> bool {
        never_zero(&simp(&self.tree(l)))
    }
    /// The level `u` with `l = u + 1`: a type in `Sort l` is in `Type u`.
    /// `None` where `l` may be `0`, the level of a proposition's proofs.
    pub fn level_below(&mut self, l: LevelId) -> Option<LevelId> {
        match self.level_node(l) {
            Level::Succ(u) => Some(u),
            Level::Max(a, b) => {
                let (a, b) = (self.level_below(a)?, self.level_below(b)?);
                Some(self.level(Level::Max(a, b)))
            }
            Level::IMax(a, b) if self.level_never_zero(b) => {
                let (a, b) = (self.level_below(a)?, self.level_below(b)?);
                Some(self.level(Level::Max(a, b)))
            }
            _ => None,
        }
    }
}

fn simp(l: &L) -> L {
    match l {
        L::Succ(a) => L::Succ(Box::new(simp(a))),
        L::Max(a, b) => match (simp(a), simp(b)) {
            (L::Zero, x) | (x, L::Zero) => x,
            (x, y) => L::Max(Box::new(x), Box::new(y)),
        },
        L::IMax(a, b) => match simp(b) {
            L::Zero => L::Zero,
            b if never_zero(&b) => simp(&L::Max(a.clone(), Box::new(b))),
            b => L::IMax(Box::new(simp(a)), Box::new(b)),
        },
        x => x.clone(),
    }
}

fn never_zero(l: &L) -> bool {
    match l {
        L::Succ(_) => true,
        L::Max(a, b) => never_zero(a) || never_zero(b),
        L::IMax(_, b) => never_zero(b),
        L::Zero | L::Param(_) => false,
    }
}

/// A parameter that can make `l` zero; `l` is simplified and not `Zero`.
fn zero_param(l: &L) -> Option<Name> {
    match l {
        L::Param(p) => Some(*p),
        L::Max(a, b) => zero_param(a).or_else(|| zero_param(b)),
        L::IMax(_, b) => zero_param(b),
        L::Zero | L::Succ(_) => None,
    }
}

/// A parameter on which an `imax` of `l` depends.
fn split(l: &L) -> Option<Name> {
    match l {
        L::IMax(a, b) => zero_param(b).or_else(|| split(a)).or_else(|| split(b)),
        L::Succ(a) => split(a),
        L::Max(a, b) => split(a).or_else(|| split(b)),
        L::Zero | L::Param(_) => None,
    }
}

fn subst(l: &L, p: Name, by: &L) -> L {
    match l {
        L::Param(q) if *q == p => by.clone(),
        L::Succ(a) => L::Succ(Box::new(subst(a, p, by))),
        L::Max(a, b) => L::Max(Box::new(subst(a, p, by)), Box::new(subst(b, p, by))),
        L::IMax(a, b) => L::IMax(Box::new(subst(a, p, by)), Box::new(subst(b, p, by))),
        x => x.clone(),
    }
}

/// The terms of an `imax`-free level: `(Some(p), k)` is `p + k`, `(None, k)` is `k`.
fn flatten(l: &L, k: u32, out: &mut Vec<(Option<Name>, u32)>) {
    match l {
        L::Zero => out.push((None, k)),
        L::Param(p) => out.push((Some(*p), k)),
        L::Succ(a) => flatten(a, k + 1, out),
        L::Max(a, b) => {
            flatten(a, k, out);
            flatten(b, k, out);
        }
        L::IMax(..) => unreachable!("split removes every imax before flatten"),
    }
}

fn leq(a: &L, b: &L) -> bool {
    let (a, b) = (simp(a), simp(b));
    if let Some(p) = split(&a).or_else(|| split(&b)) {
        let up = L::Succ(Box::new(L::Param(p)));
        return leq(&subst(&a, p, &L::Zero), &subst(&b, p, &L::Zero))
            && leq(&subst(&a, p, &up), &subst(&b, p, &up));
    }
    let (mut fa, mut fb) = (Vec::new(), Vec::new());
    flatten(&a, 0, &mut fa);
    flatten(&b, 0, &mut fb);
    fa.iter().all(|&(p, k)| match p {
        None => k == 0 || fb.iter().any(|&(_, kb)| kb >= k),
        Some(p) => fb.iter().any(|&(q, kb)| q == Some(p) && kb >= k),
    })
}
