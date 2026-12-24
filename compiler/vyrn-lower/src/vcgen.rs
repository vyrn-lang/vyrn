//! `vcgen`: the tactic that turns the triple of a toy body (`model`) into its
//! named goals, by the weakest precondition std/logic's `Vyrn.wp` computes.
//!
//! Nothing here is trusted. The tactic mirrors `Vyrn.wp` to name each goal
//! and to find its certificate; the proof is `Vyrn.toy_sound` applied to the
//! body's model and the certificates, and only the logic kernel's check of
//! it counts. A goal the mirror names wrongly, or a certificate it gets
//! wrong, makes the kernel refuse the proof: it fails to prove, and never
//! proves wrongly.
//!
//! # Goals
//!
//! Each goal is a list of premises and a conclusion, each a [`Poly`] meaning
//! `0 <= p`, as `Vyrn.F.goals` lists them. Its [`Ob`] is the obligation it
//! comes from, whose [`Ob::name`] a `proof` block's `case` spells.
//!
//! # Contracts
//!
//! A loop's model carries the invariant its clause states, and the tactic
//! adds candidates to it: each premise of the body's precondition and each
//! bound a literal store before the loop gives a local. A candidate whose
//! entry or turn goal finds no certificate is dropped, and the rest are
//! tried again, until none is dropped (Houdini). The candidates are proof
//! annotations only: `Vyrn.Stmt.run` never reads a loop's invariant.

use vyrn_frontend::ast::{self, ProofCase};
use vyrn_frontend::core::check::Raises;
use vyrn_frontend::core::check::{Guard, Site, Verdict, Why};
use vyrn_frontend::core::{rows, Body, St};
use vyrn_frontend::trap::Rule;
use vyrn_prove::omega::{self, Row};

use crate::model::{self, Ex, Logic, Poly, Slots, Stmt, Types, Typing};

/// The obligation a goal comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ob {
    /// A check row of the body, by the rule it raises.
    Check(Raises),
    /// The invariant of the `n`th loop, from 0 in source order, where it
    /// starts (`entry`) or where a turn ends; `cand` names a candidate the
    /// tactic added, `None` the clause's own.
    Inv {
        n: usize,
        entry: bool,
        cand: Option<usize>,
    },
    /// An operation's value within `Int64`; the local a set gives it, where
    /// one does.
    Fits(Option<usize>),
    /// A run that traps or falls off the body's end.
    Never,
    /// A write `setF` reads by binding the local it writes: the goal under
    /// the binder holds the obligations, each named by its own.
    Set,
    /// A premise the typing gives: a local or an element within its type's
    /// bounds, which a refusal leaves unsaid.
    Typed,
}

impl Ob {
    /// The name a `case` spells for the goal, in the `n`th loop where it
    /// comes from loop `n`'s rows.
    pub fn name(self, loops: &[Option<usize>]) -> String {
        let prefix = |line: usize| {
            let n = loops.iter().position(|l| *l == Some(line)).unwrap_or(0);
            loop_name(n)
        };
        match self {
            Ob::Check(Raises::Result) => "result".into(),
            Ob::Check(Raises::Invariant { line, entry }) => {
                format!("{}.{}", prefix(line), if entry { "entry" } else { "keeps" })
            }
            Ob::Check(Raises::Measure { line, .. }) => format!("{}.ends", prefix(line)),
            Ob::Check(Raises::Clause) => "pre".into(),
            Ob::Check(Raises::Let | Raises::Depends { .. }) => "promise".into(),
            Ob::Check(_) => "index".into(),
            Ob::Inv { n, entry, .. } => {
                format!("{}.{}", loop_name(n), if entry { "entry" } else { "keeps" })
            }
            Ob::Fits(_) => "fits".into(),
            Ob::Never | Ob::Set | Ob::Typed => "result".into(),
        }
    }
}

/// `loop` for the first loop, `loop2` for the second.
fn loop_name(n: usize) -> String {
    match n {
        0 => "loop".into(),
        n => format!("loop{}", n + 1),
    }
}

/// A formula of `Vyrn.F`, each atom and binder labelled with its obligation.
#[derive(Clone, Debug, PartialEq)]
enum F {
    Tt,
    Atom(Poly, Ob),
    And(Box<F>, Box<F>),
    Imp(Box<F>, Box<F>),
    Tru(usize, Box<F>, Box<F>),
    /// `all` (false) or `any` (true) local `k` in `lo..hi`.
    Bind(bool, usize, Poly, Poly, Box<F>, Ob),
    /// `F.laws o t`: the relations keep the laws of the orders `o` and the
    /// `Then`s `t` ([`Typing::o`], [`Typing::t`]).
    Laws(Vec<usize>, Vec<(usize, (usize, usize))>),
}

impl F {
    /// The formula's nodes, counted up to `cap`.
    fn size(&self, cap: usize) -> usize {
        // Walks each right spine in a loop and recurses into the left side,
        // whose depth past `DEPTH` counts as the cap: no allocation, and a
        // stack no formula can exhaust.
        const DEPTH: usize = 1 << 10;
        fn go(mut f: &F, n: &mut usize, cap: usize, depth: usize) {
            loop {
                *n += 1;
                if *n >= cap {
                    return;
                }
                f = match f {
                    F::And(a, b) | F::Imp(a, b) | F::Tru(_, a, b) => {
                        if depth >= DEPTH {
                            *n = cap;
                            return;
                        }
                        go(a, n, cap, depth + 1);
                        b
                    }
                    F::Bind(.., b, _) => b,
                    F::Tt | F::Atom(..) | F::Laws(..) => return,
                };
            }
        }
        let mut n = 0;
        go(self, &mut n, cap, 0);
        n.min(cap)
    }
}

/// The most nodes a body's formula may hold. Each branch copies what
/// follows it, so a chain of them doubles the formula at each; a body past
/// this is left to the walk, at a cost no input can raise.
const NODES: usize = 1 << 16;

/// The most premises and goals the goals of one body may hold together:
/// each goal copies its premises, so a chain of branches multiplies them.
const PREMISES: usize = 1 << 22;

/// The most goals a body with no proof block may hand the kernel
/// ([`removed`]).
const GOALS: usize = 1 << 12;

/// The most goals one round of a whole proof's invariant search states:
/// past it the body is left to the walk, as dropping candidates seldom
/// brings so many under [`GOALS`].
const SEARCHED: usize = 1 << 14;

fn and(a: F, b: F) -> F {
    F::And(Box::new(a), Box::new(b))
}

fn imp(h: F, b: F) -> F {
    F::Imp(Box::new(h), Box::new(b))
}

fn ff(ob: Ob) -> F {
    F::Atom(Poly::constant(-1), ob)
}

/// The formula `Logic::conj` writes: each `0 <= l`, then each quantifier.
fn conj(ls: &[Poly], qs: &[model::Quant], ob: impl Fn(usize) -> Ob) -> F {
    let quants = (qs.iter().rev()).fold(F::Tt, |acc, q| {
        let o = ob(ls.len());
        let b = (q.body.iter().rev()).fold(F::Tt, |acc, l| and(F::Atom(l.clone(), o), acc));
        let b = (q.inner.iter().rev()).fold(b, |b, (j, lo)| {
            F::Bind(false, *j, lo.clone(), lo.clone().shift(1), Box::new(b), o)
        });
        let b = match q.k == model::Quant::NONE {
            true => b,
            false => F::Bind(q.any, q.k, q.lo.clone(), q.hi.clone(), Box::new(b), o),
        };
        let b = (q.guard.iter().rev()).fold(b, |b, g| imp(F::Atom(g.clone(), Ob::Never), b));
        and(b, acc)
    });
    (ls.iter().enumerate().rev()).fold(quants, |acc, (i, l)| and(F::Atom(l.clone(), ob(i)), acc))
}

/// `Poly.free`: no term reads local `x` or an element at it.
fn free(p: &Poly, x: usize) -> bool {
    !p.reads(x)
}

/// `Side.free`: no comparison of `s` reads local `k`.
fn side_free(s: &[Vec<Poly>], k: usize) -> bool {
    s.iter().flatten().all(|p| free(p, k))
}

/// `F.prem`: `b` under each `0 <= p` of `c`.
fn prem(c: &[Poly], b: F) -> F {
    (c.iter().rev()).fold(b, |b, p| imp(F::Atom(p.clone(), Ob::Never), b))
}

/// `F.under`: `b` under each alternative of `s`, one of which holds.
fn under(s: &[Vec<Poly>], b: F) -> F {
    match s {
        [] => F::Tt,
        [c] => prem(c, b),
        [c, r @ ..] => and(prem(c, b.clone()), under(r, b)),
    }
}

/// `elemIdx`: the index element atom `c` of array `a` reads.
fn elem_idx(a: usize, c: usize) -> Option<Poly> {
    match model::atomic(c) {
        model::Atomic::Read { a: b, r: 1, j } if b == a => Some(Poly::var(j, 1)),
        model::Atomic::Read { a: b, r: 2, j } if b == a => Some(Poly::constant(j as i128)),
        _ => None,
    }
}

/// `Poly.noElem` and, with `len`, `Poly.off`: no term reads an element of
/// array `a`, nor (`len`) its length.
fn clear(p: &Poly, a: usize, len: bool) -> bool {
    let at = model::len_at(a);
    (p.ts.keys().flatten())
        .all(|c| elem_idx(a, *c).is_none() && !(len && Some(*c) == at) && !model::rel_on(a, *c))
}

/// `wordy`: whether atom `c` holds a word, a local or an element.
fn wordy(c: usize) -> bool {
    c < model::ATOMS || (c - model::ATOMS) % 3 != 0
}

/// `wOk` with `vWord`: the word atom `v` is, where it is a local or an
/// element of an array other than `a`, which a relation atom may hold, or
/// `zeroW` where `v` is `0`.
fn word_of(a: usize, v: &Poly) -> Option<usize> {
    // `0`, which a pop leaves past the end, is the word of `zeroW`.
    if v.c == 0 && v.ts.is_empty() {
        return Some(zero_w());
    }
    let mut ts = v.ts.iter();
    let (m, k) = ts.next()?;
    let w = match (m.as_slice(), *k, ts.next()) {
        ([w], 1, None) if v.c == 0 => *w,
        _ => return None,
    };
    (w < model::SPAN && wordy(w) && !model::reads_arr(a, w)).then_some(w)
}

/// `Vyrn.zeroW`: an atom whose word is `0` in every state.
fn zero_w() -> usize {
    model::ATOMS
}

/// What `upd1` reads of array `a`'s write: index `j`, value `v` (the word
/// atom `w`, where it is one), length `len`, and the fact's obligation.
struct Upd<'a> {
    a: usize,
    j: &'a Poly,
    v: &'a Poly,
    w: usize,
    len: &'a Poly,
    l: &'a Poly,
    ob: Ob,
}

impl Upd<'_> {
    /// The three cases on whether element atom index `t` is `j`: below,
    /// above, equal.
    fn cases(&self, t: &Poly, other: F, equal: F) -> F {
        let (tj, jt) = (t.plus(self.j, -1), self.j.plus(t, -1));
        let atom = |p: Poly| F::Atom(p, self.ob);
        and(
            imp(atom(tj.clone().shift(-1)), other.clone()),
            and(
                imp(atom(jt.clone().shift(-1)), other),
                imp(atom(tj), imp(atom(jt), equal)),
            ),
        )
    }

    /// `relPart`: part `p` of a relation atom, `w` where `p` is the element
    /// at `j`, else `p`.
    fn part(&self, p: usize, k: &dyn Fn(usize) -> Option<F>) -> Option<F> {
        match elem_idx(self.a, p) {
            None => k(p),
            Some(t) => Some(self.cases(&t, k(p)?, k(self.w)?)),
        }
    }

    /// `upd1`: `0 <= l` after the write, as a formula before, with a case for
    /// each element atom and each relation atom over `a` of `rs`.
    fn at(
        &self,
        rs: &[usize],
        keeps: &[usize],
        eqs: &[usize],
        ren: &[(usize, usize)],
    ) -> Option<F> {
        let Some((&c, rest)) = rs.split_first() else {
            let mut acc = self.l.clone();
            for c in eqs.iter().rev() {
                acc = acc.subst(*c, self.v)?;
            }
            let of = |c: usize| ren.iter().find(|p| p.0 == c).map_or(c, |p| p.1);
            let acc = acc.rename(of)?;
            return Some(F::Atom(
                acc.subst(model::len_at(self.a)?, self.len)?,
                self.ob,
            ));
        };
        let with = |c: usize, xs: &[usize]| {
            std::iter::once(c)
                .chain(xs.iter().copied())
                .collect::<Vec<_>>()
        };
        if model::rel_on(self.a, c) {
            if ren.iter().any(|p| p.0 == c) {
                return self.at(rest, keeps, eqs, ren);
            }
            let (k, x, y) = model::rel_parts(c)?;
            return self.part(x, &|x| {
                self.part(y, &|y| {
                    let ren: Vec<_> = std::iter::once((c, model::rel_at(k, x, y)?))
                        .chain(ren.iter().copied())
                        .collect();
                    self.at(rest, keeps, eqs, &ren)
                })
            });
        }
        if keeps.contains(&c) || eqs.contains(&c) {
            return self.at(rest, keeps, eqs, ren);
        }
        let Some(t) = elem_idx(self.a, c) else {
            return self.at(rest, keeps, eqs, ren);
        };
        let keep = self.at(rest, &with(c, keeps), eqs, ren)?;
        let eq = self.at(rest, keeps, &with(c, eqs), ren)?;
        Some(self.cases(&t, keep, eq))
    }
}

impl F {
    fn free(&self, x: usize) -> bool {
        match self {
            F::Tt => true,
            F::Atom(l, _) => free(l, x),
            F::And(a, b) | F::Imp(a, b) => a.free(x) && b.free(x),
            F::Tru(y, a, b) => *y != x && a.free(x) && b.free(x),
            F::Bind(_, k, lo, hi, b, _) => *k != x && free(lo, x) && free(hi, x) && b.free(x),
            F::Laws(..) => true,
        }
    }

    /// `F.keeps`: no atom reads local `x` outside a binder of `x`.
    fn keeps(&self, x: usize) -> bool {
        match self {
            F::Tt | F::Laws(..) => true,
            F::Atom(l, _) => free(l, x),
            F::And(a, b) | F::Imp(a, b) => a.keeps(x) && b.keeps(x),
            F::Tru(y, a, b) => *y != x && a.keeps(x) && b.keeps(x),
            F::Bind(_, k, lo, hi, b, _) => free(lo, x) && free(hi, x) && (*k == x || b.keeps(x)),
        }
    }

    fn subst(&self, x: usize, e: &Poly) -> Option<F> {
        let local = x < model::ATOMS;
        Some(match self {
            F::Tt => F::Tt,
            F::Laws(..) => self.clone(),
            F::Atom(l, ob) if local && l.clean(x) => F::Atom(l.subst(x, e)?, *ob),
            F::Atom(..) => return None,
            F::And(a, b) => and(a.subst(x, e)?, b.subst(x, e)?),
            F::Imp(a, b) => imp(a.subst(x, e)?, b.subst(x, e)?),
            F::Tru(y, _, _) if *y == x => return None,
            F::Tru(y, a, b) => F::Tru(*y, Box::new(a.subst(x, e)?), Box::new(b.subst(x, e)?)),
            F::Bind(any, k, lo, hi, b, ob)
                if *k != x && free(e, *k) && local && lo.clean(x) && hi.clean(x) =>
            {
                let b = Box::new(b.subst(x, e)?);
                F::Bind(*any, *k, lo.subst(x, e)?, hi.subst(x, e)?, b, *ob)
            }
            F::Bind(..) => return None,
        })
    }

    /// `F.upd`.
    fn upd(&self, a: usize, j: &Poly, v: &Poly, len: &Poly) -> Option<F> {
        let at = model::len_at(a)?;
        let both = |p: &F, q: &F| Some((p.upd(a, j, v, len)?, q.upd(a, j, v, len)?));
        Some(match self {
            F::Tt => F::Tt,
            F::Laws(..) => self.clone(),
            F::Atom(l, ob) => {
                let atoms = || (l.ts.keys().flatten()).copied();
                let rels: std::collections::BTreeSet<usize> =
                    atoms().filter(|c| model::rel_on(a, *c)).collect();
                let w = match word_of(a, v) {
                    Some(w) => w,
                    // No relation atom reads `w` then.
                    None if rels.is_empty() => zero_w(),
                    None => return None,
                };
                let elems: std::collections::BTreeSet<usize> =
                    atoms().filter(|c| elem_idx(a, *c).is_some()).collect();
                let rs: Vec<usize> = elems.into_iter().chain(rels).collect();
                Upd {
                    a,
                    j,
                    v,
                    w,
                    len,
                    l,
                    ob: *ob,
                }
                .at(&rs, &[], &[], &[])?
            }
            F::And(p, q) => {
                let (p, q) = both(p, q)?;
                and(p, q)
            }
            F::Imp(p, q) => {
                let (p, q) = both(p, q)?;
                imp(p, q)
            }
            F::Tru(x, p, q) => {
                let (p, q) = both(p, q)?;
                F::Tru(*x, Box::new(p), Box::new(q))
            }
            F::Bind(any, k, lo, hi, b, ob)
                if free(j, *k)
                    && free(v, *k)
                    && free(len, *k)
                    && clear(lo, a, false)
                    && clear(hi, a, false) =>
            {
                let b = Box::new(b.upd(a, j, v, len)?);
                F::Bind(*any, *k, lo.subst(at, len)?, hi.subst(at, len)?, b, *ob)
            }
            F::Bind(..) => return None,
        })
    }

    fn resolve(&self, x: usize, t: &[Vec<Poly>], f: &[Vec<Poly>]) -> Option<F> {
        Some(match self {
            F::Tt => F::Tt,
            F::Laws(..) => self.clone(),
            F::Atom(l, _) if !free(l, x) => return None,
            F::Atom(..) => self.clone(),
            F::And(a, b) => and(a.resolve(x, t, f)?, b.resolve(x, t, f)?),
            F::Imp(h, _) if !h.free(x) => return None,
            F::Imp(h, b) => imp((**h).clone(), b.resolve(x, t, f)?),
            F::Tru(y, a, b) if *y == x => {
                and(under(t, a.resolve(x, t, f)?), under(f, b.resolve(x, t, f)?))
            }
            F::Tru(y, a, b) => F::Tru(
                *y,
                Box::new(a.resolve(x, t, f)?),
                Box::new(b.resolve(x, t, f)?),
            ),
            F::Bind(any, k, lo, hi, b, ob)
                if *k != x
                    && free(lo, x)
                    && free(hi, x)
                    && side_free(t, *k)
                    && side_free(f, *k) =>
            {
                let b = Box::new(b.resolve(x, t, f)?);
                F::Bind(*any, *k, lo.clone(), hi.clone(), b, *ob)
            }
            F::Bind(..) => return None,
        })
    }

    /// `F.goals`: each atom or binder under the premises of the
    /// implications above it, the latest premise first.
    fn goals(&self, hs: &[F], out: &mut Vec<Goal>, left: &mut usize) -> Option<()> {
        match self {
            F::Tt => {}
            // An `all` whose local no premise binds takes the local as it
            // stands, its range as premises; the premises that read the
            // local's old value go.
            F::Bind(false, k, lo, hi, b, _)
                if *k < model::ATOMS
                    && free(lo, *k)
                    && free(hi, *k)
                    && hs.iter().all(|h| h.free(*k) || !h.keeps(*k)) =>
            {
                let at = |p: Poly| F::Atom(p, Ob::Never);
                let kept: Vec<F> = hs.iter().filter(|h| h.keeps(*k)).cloned().collect();
                let hs = add_hyp(&at(Poly::var(*k, 1).plus(lo, -1)), &kept);
                let hs = add_hyp(&at(hi.plus(&Poly::var(*k, 1), -1).shift(-1)), &hs);
                b.goals(&hs, out, left)?;
            }
            F::Atom(_, ob) | F::Bind(.., ob) => {
                *left = left.checked_sub(hs.len() + 1)?;
                out.push(Goal {
                    hyps: hs.to_vec(),
                    goal: self.clone(),
                    ob: *ob,
                })
            }
            F::And(a, b) => {
                a.goals(hs, out, left)?;
                b.goals(hs, out, left)?;
            }
            F::Imp(h, b) => b.goals(&add_hyp(h, hs), out, left)?,
            // A Bool local is nonzero (`x >= 1` or `-x >= 1`) or zero.
            F::Tru(x, a, b) if *x < model::ATOMS => {
                let at = |p: Poly| F::Atom(p, Ob::Never);
                a.goals(&add_hyp(&at(Poly::var(*x, 1).shift(-1)), hs), out, left)?;
                a.goals(&add_hyp(&at(Poly::var(*x, -1).shift(-1)), hs), out, left)?;
                let hs = add_hyp(&at(Poly::var(*x, 1)), hs);
                b.goals(&add_hyp(&at(Poly::var(*x, -1)), &hs), out, left)?;
            }
            F::Tru(..) | F::Laws(..) => return None,
        }
        Some(())
    }

    /// `F.ren`: local `k` read as local `y`.
    fn ren(&self, k: usize, y: usize) -> Option<F> {
        Some(match self {
            F::Tt => F::Tt,
            F::Laws(..) => self.clone(),
            F::Atom(l, ob) => F::Atom(ren(l, k, y)?, *ob),
            F::And(a, b) => and(a.ren(k, y)?, b.ren(k, y)?),
            F::Imp(a, b) => imp(a.ren(k, y)?, b.ren(k, y)?),
            F::Tru(x, _, _) if *x == k => return None,
            F::Tru(x, a, b) => F::Tru(*x, Box::new(a.ren(k, y)?), Box::new(b.ren(k, y)?)),
            F::Bind(_, j, ..) if *j == k || *j == y => return None,
            F::Bind(any, j, lo, hi, b, ob) => {
                let b = Box::new(b.ren(k, y)?);
                F::Bind(*any, *j, ren(lo, k, y)?, ren(hi, k, y)?, b, *ob)
            }
        })
    }

    /// `F.inst`: the body `self` of a binder of `k`, at local `y`.
    fn inst(&self, k: usize, y: usize) -> Option<F> {
        if !(k < model::ATOMS && y < model::ATOMS && y < model::WIDE && y != k) {
            return None;
        }
        self.ren(k, y).filter(|b| b.free(k))
    }
}

/// `Poly.ren`: atom `k` read as `y`, and an element at `k` as one at `y`.
fn ren(p: &Poly, k: usize, y: usize) -> Option<Poly> {
    let one0 = |c: usize| match model::atomic(c) {
        _ if c == k => Some(y),
        model::Atomic::Read { a, r: 1, j } if j == k => model::get_at(a, y),
        _ => Some(c),
    };
    // `ren1`: a relation atom's parts renamed, where they stay below `span`.
    let one = |c: usize| match model::rel_parts(c) {
        Some((r, x, z)) => match (one0(x)?, one0(z)?) {
            (x, z) if x < model::SPAN && z < model::SPAN => model::rel_at(r, x, z),
            _ => Some(c),
        },
        None => one0(c),
    };
    let mut out = Poly::constant(p.c);
    for (m, v) in &p.ts {
        let t = m.iter().try_fold(Poly::constant(*v), |acc, &c| {
            acc.mul(&Poly::var(one(c)?, 1))
        })?;
        out = out.plus(&t, 1);
    }
    Some(out)
}

/// `addHyp`: `hs` with `h`, each conjunct of it a premise of its own.
fn add_hyp(h: &F, hs: &[F]) -> Vec<F> {
    let mut out = hs.to_vec();
    fn push(h: &F, out: &mut Vec<F>) {
        match h {
            F::Tt => {}
            F::And(a, b) => {
                push(a, out);
                push(b, out);
            }
            _ => out.insert(0, h.clone()),
        }
    }
    push(h, &mut out);
    out
}

/// `atomsOf`: the atom premises, in order.
fn atoms_of(hs: &[F]) -> Vec<Poly> {
    (hs.iter())
        .filter_map(|h| match h {
            F::Atom(l, _) => Some(l.clone()),
            _ => None,
        })
        .collect()
}

/// `geq y lo`: `y - lo`.
fn geq(y: usize, lo: &Poly) -> Poly {
    Poly::var(y, 1).plus(lo, -1)
}

/// `below y hi`: `hi - 1 - y`.
fn below(y: usize, hi: &Poly) -> Poly {
    hi.clone().shift(-1).plus(&Poly::var(y, 1), -1)
}

/// `eqP y n`: `y - n`.
fn eq_p(y: usize, n: usize) -> Poly {
    Poly::var(y, 1).shift(-(n as i128))
}

/// `eqR a y n`: `a[y] - a[n]`.
fn eq_r(a: usize, y: usize, n: usize) -> Option<Poly> {
    let (g, l) = (model::get_at(a, y)?, model::lit_at(a, n as i128)?);
    Some(Poly::var(g, 1).plus(&Poly::var(l, 1), -1))
}

/// The literals a pinned index is tried at.
const PINS: usize = 8;

/// A proof of `Vyrn.Pf`.
#[derive(Clone, Debug)]
enum Pf {
    Arith(PCert),
    Scale(usize, PCert),
    Tt,
    AndI(Box<Pf>, Box<Pf>),
    ImpI(Box<Pf>),
    AllI(usize, Box<Pf>),
    Snoc(usize, Box<Pf>),
    AnyI(usize, Box<Pf>),
    AllE(usize, usize, Box<Pf>),
    AnyE(usize, usize, Box<Pf>),
    ImpE(usize, Box<Pf>, Box<Pf>),
    Pick(usize, usize, Box<Pf>),
    /// `letP y l`: a fresh local `y` that holds `l`.
    Let(usize, Poly, PCert, PCert, Box<Pf>),
    Same(usize, usize, usize, PCert, PCert, Box<Pf>),
    Cong(Cong, PCert, PCert, Box<Pf>),
    /// `congv k x x' w left`: relation `k` with word atom `x` read as with
    /// `x'`, which holds the same value.
    CongV([usize; 4], bool, PCert, PCert, Box<Pf>),
    /// `cases l`: the goal where `0 <= l`, then where `l < 0`.
    Cases(Poly, Box<Pf>, Box<Pf>),
    /// `relb c`: relation atom `c` is `0` or `1`.
    Relb(usize, Box<Pf>),
    /// `law j c`: the laws premise `j` states give of relation atom `c`.
    Law(usize, usize, Box<Pf>),
    Void(PCert),
}

/// `cong k a y z w el left`: relation `k` with the word of local `y` (of
/// `a[y]` where `el`) read as with that of `z`, in its first part where
/// `left`, the other part `w`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cong {
    k: usize,
    a: usize,
    y: usize,
    z: usize,
    w: usize,
    el: bool,
    left: bool,
}

impl Cong {
    /// `eqC`: the two relation atoms' difference, zero where `y` and `z`
    /// hold one value.
    fn eq(&self) -> Option<Poly> {
        let word = |y: usize| match self.el {
            true => model::get_at(self.a, y),
            false => Some(y),
        };
        let side = |x: usize| match self.left {
            true => model::rel_at(self.k, x, self.w),
            false => model::rel_at(self.k, self.w, x),
        };
        let (p, q) = (side(word(self.y)?)?, side(word(self.z)?)?);
        Some(Poly::var(p, 1).plus(&Poly::var(q, 1), -1))
    }
}

/// A congruence step of a relation atom's part.
enum Step {
    Idx(Cong, PCert, PCert),
    Val([usize; 4], bool, PCert, PCert),
}

/// Adds to `more` the premises that read relation atom `from` as `to`,
/// one part at a time, and their steps to `steps`; `None` where a part
/// holds no word the premises show equal.
fn rel_path(from: usize, to: usize, more: &mut Vec<F>, steps: &mut Vec<Step>) -> Option<()> {
    let ((k, fx, fy), (k2, tx, ty)) = (model::rel_parts(from)?, model::rel_parts(to)?);
    if k != k2 || from == to {
        return None;
    }
    // `left`: the first part moves from `u` to `v`, the second is `w`. A
    // path is a value step then an index step; its equalities read either
    // way, so `part` tries it from each end.
    let mut link = |u: usize, v: usize, w: usize, left: bool| -> Option<()> {
        let atoms = atoms_of(more);
        let both = |p: &Poly| {
            let c = certificate(&atoms, p, Reach::Linear)?;
            let d = certificate(&atoms, &p.scale(-1), Reach::Linear)?;
            Some((c, d))
        };
        let idx = |u: usize, v: usize| match (model::atomic(u), model::atomic(v)) {
            (model::Atomic::Read { a, r: 1, j: y }, model::Atomic::Read { a: b, r: 1, j: z })
                if a == b =>
            {
                Some((a, y, z))
            }
            _ => None,
        };
        let (side, mut push) = (
            |x: usize| match left {
                true => model::rel_at(k, x, w),
                false => model::rel_at(k, w, x),
            },
            |p: Poly, step: Step, more: &mut Vec<F>| {
                more.insert(0, F::Atom(p.scale(-1), Ob::Never));
                more.insert(0, F::Atom(p, Ob::Never));
                steps.push(step);
            },
        );
        let diff =
            |x: usize, y: usize| Some(Poly::var(side(x)?, 1).plus(&Poly::var(side(y)?, 1), -1));
        if let Some((c, d)) = both(&eq_l(u, v)) {
            let p = diff(u, v)?;
            push(p, Step::Val([k, u, v, w], left, c, d), more);
            return Some(());
        }
        let mut ms = vec![u];
        for p in &atoms {
            for &c in p.ts.keys().flatten() {
                if idx(c, v).is_some() && !ms.contains(&c) {
                    ms.push(c);
                }
            }
        }
        for m in ms {
            let Some((a, y, z)) = idx(m, v) else { continue };
            if both(&eq_l(y, z)).is_none() {
                continue;
            }
            if m != u {
                let Some((c, d)) = both(&eq_l(u, m)) else {
                    continue;
                };
                let p = diff(u, m)?;
                push(p, Step::Val([k, u, m, w], left, c, d), more);
            }
            // The certificates read the premises the step above added.
            let atoms = atoms_of(more);
            let i = (
                certificate(&atoms, &eq_l(y, z), Reach::Linear)?,
                certificate(&atoms, &eq_l(y, z).scale(-1), Reach::Linear)?,
            );
            let g = Cong {
                k,
                a,
                y,
                z,
                w,
                el: true,
                left,
            };
            push(g.eq()?, Step::Idx(g, i.0, i.1), more);
            return Some(());
        }
        None
    };
    let mut part = |u: usize, v: usize, w: usize, left: bool| match u == v {
        true => Some(()),
        false => link(u, v, w, left).or_else(|| link(v, u, w, left)),
    };
    part(fx, tx, fy, true)?;
    part(fy, ty, tx, false)
}

/// `eqL y z`: `y - z`.
fn eq_l(y: usize, z: usize) -> Poly {
    Poly::var(y, 1).plus(&Poly::var(z, 1), -1)
}

/// The relation atoms `p` reads.
fn rels(p: &Poly, out: &mut Vec<usize>) {
    for &c in p.ts.keys().flatten() {
        if model::rel_parts(c).is_some() && !out.contains(&c) {
            out.push(c);
        }
    }
}

/// How a proof search closes an atom goal of an obligation from atom
/// premises: a certificate for the goal times a multiplier.
type Close<'a> = &'a dyn Fn(&[Poly], &Poly, Ob) -> Option<(i128, PCert)>;

/// `arith`, or `scale` for a multiplier past 1.
fn arith((mu, c): (i128, PCert)) -> Pf {
    match mu {
        1 => Pf::Arith(c),
        mu => Pf::Scale(mu as usize, c),
    }
}

/// An `all` premise read at a local: its number among the premises then,
/// and the certificates of the local's range, where the premises show it;
/// else the instance stays a premise guarded by the range.
type AllStep = (usize, Option<((i128, PCert), (i128, PCert))>);

/// `p` under the `all` premises `steps` read at `y`.
fn alls_e(steps: Vec<AllStep>, y: usize, mut p: Pf) -> Pf {
    for (j, cs) in steps.into_iter().rev() {
        if let Some((c1, c2)) = cs {
            p = Pf::ImpE(
                0,
                Box::new(arith(c1)),
                Box::new(Pf::ImpE(0, Box::new(arith(c2)), Box::new(p))),
            );
        }
        p = Pf::AllE(j, y, Box::new(p));
    }
    p
}

/// Whether the premises `hs` hold each conjunct of `f`.
fn has(hs: &[F], f: &F) -> bool {
    match f {
        F::Tt => true,
        F::And(a, b) => has(hs, a) && has(hs, b),
        f => hs.contains(f),
    }
}

/// The search for a [`Pf`]: the fresh locals it takes run from `next` to
/// `end`, past [`Slots::bound`].
struct Search<'a> {
    close: Close<'a>,
    next: usize,
    end: usize,
    /// The search steps left, so a goal with no proof ends.
    fuel: usize,
    /// The `any` premises read at a witness on the path so far: a second
    /// witness of one reads nothing new.
    used: Vec<F>,
    /// Whether the search reads its `all` and `any` premises at a value:
    /// a first search that does not stays among few premises.
    deep: bool,
    /// Whether an atom no certificate closes is tried as premises with no
    /// model ([`Pf::Void`]); a law or a congruence step tries it always.
    void: bool,
}

/// The search steps one goal's proof may take.
const STEPS: usize = 2000;

impl Search<'_> {
    fn fresh(&mut self) -> Option<usize> {
        let y = self.next;
        self.next += 1;
        (y < self.end).then_some(y)
    }

    /// A proof of `g` from `hs`; `depth` bounds the nested quantifier steps.
    fn prove(&mut self, hs: &[F], g: &F, depth: usize) -> Option<Pf> {
        self.fuel = self.fuel.checked_sub(1)?;
        // A premise `h ==> b` whose `h` the atom premises show gives `b`,
        // as a call's clause guarded by its result does.
        for (j, h) in hs.iter().enumerate() {
            let F::Imp(a, b) = h else { continue };
            let F::Atom(l, _) = &**a else { continue };
            if has(hs, b) {
                continue;
            }
            let Some(c) = certificate(&atoms_of(hs), l, Reach::Linear) else {
                continue;
            };
            let p = self.prove(&add_hyp(b, hs), g, depth)?;
            return Some(Pf::ImpE(j, Box::new(Pf::Arith(c)), Box::new(p)));
        }
        match g {
            F::Tt => Some(Pf::Tt),
            F::Laws(..) => None,
            F::And(a, b) => Some(Pf::AndI(
                Box::new(self.prove(hs, a, depth)?),
                Box::new(self.prove(hs, b, depth)?),
            )),
            F::Imp(h, b) => {
                let more = add_hyp(h, hs);
                // A guard the premises refute closes every goal under it,
                // as a case of an update's index the step rules out.
                if let F::Atom(..) = &**h {
                    if let Some(c) =
                        certificate(&atoms_of(&more), &Poly::constant(-1), Reach::Linear)
                    {
                        return Some(Pf::ImpI(Box::new(Pf::Void(c))));
                    }
                }
                Some(Pf::ImpI(Box::new(self.prove(&more, b, depth)?)))
            }
            // A premise set with no model, as an empty range leaves, proves any atom.
            F::Atom(l, ob) => (self.atom(hs, l, *ob))
                .or_else(|| {
                    let c = (self.close)(&atoms_of(hs), &Poly::constant(-1), *ob)?;
                    (c.0 == 1).then(|| Pf::Void(c.1))
                })
                .or_else(|| self.lets(hs, g, *ob, depth))
                .or_else(|| {
                    self.deep
                        .then(|| self.at_goal(hs, l, g, *ob, depth))
                        .flatten()
                })
                .or_else(|| self.deep.then(|| self.any_e(hs, g, *ob, depth)).flatten())
                .or_else(|| self.back(hs, l, depth))
                .or_else(|| self.split(hs, g, depth)),
            F::Tru(..) => None,
            F::Bind(..) if depth == 0 => None,
            F::Bind(false, k, lo, hi, b, ob) => {
                let mark = self.next;
                if let Some(p) = self.all_i(hs, *k, lo, hi, b, *ob, depth) {
                    return Some(p);
                }
                self.next = mark;
                self.snoc(hs, *k, lo, hi, b, depth)
            }
            F::Bind(true, k, lo, hi, b, _) => self.any(hs, *k, lo, hi, b, depth),
        }
    }

    /// An atom goal: a certificate over the atom premises, or one after
    /// reading each element at a local the premises pin to a literal as the
    /// element at that literal.
    fn atom(&mut self, hs: &[F], l: &Poly, ob: Ob) -> Option<Pf> {
        if let Some(c) = (self.close)(&atoms_of(hs), l, ob) {
            return Some(arith(c));
        }
        let atoms = atoms_of(hs);
        let mut reads = Vec::new();
        for p in atoms.iter().chain([l]) {
            for m in p.ts.keys() {
                for &c in m {
                    if let model::Atomic::Read { a, r: 1, j } = model::atomic(c) {
                        if !reads.contains(&(a, j)) {
                            reads.push((a, j));
                        }
                    }
                }
            }
        }
        // Each pin's certificates read the premises the pins before it add.
        let mut more = hs.to_vec();
        let mut pins = Vec::new();
        for (a, y) in reads {
            let atoms = atoms_of(&more);
            let pin = (0..PINS).find_map(|n| {
                let c = certificate(&atoms, &eq_p(y, n), Reach::Linear)?;
                let d = certificate(&atoms, &eq_p(y, n).scale(-1), Reach::Linear)?;
                Some((n, c, d))
            });
            let Some((n, c, d)) = pin else { continue };
            let Some(e) = eq_r(a, y, n) else { continue };
            more.insert(0, F::Atom(e.scale(-1), Ob::Never));
            more.insert(0, F::Atom(e, Ob::Never));
            pins.push((a, y, n, c, d));
        }
        // Each relation atom of the goal, then of a premise, read as one of
        // an earlier premise, part by part, through words that hold the same
        // value.
        let mut congs = Vec::new();
        let (mut goal, mut given) = (Vec::new(), Vec::new());
        rels(l, &mut goal);
        atoms_of(&more).iter().for_each(|p| rels(p, &mut given));
        let pairs = goal.iter().map(|g| (*g, given.len()));
        let pairs = pairs.chain(given.iter().enumerate().map(|(i, g)| (*g, i)));
        for (g, upto) in pairs.collect::<Vec<_>>() {
            for d in &given[..upto] {
                let mark = (more.len(), congs.len());
                if rel_path(*d, g, &mut more, &mut congs).is_some() {
                    break;
                }
                more.drain(..more.len() - mark.0);
                congs.truncate(mark.1);
            }
        }
        // Each relation atom read as `0` or `1`, where the goal needs it.
        let mut bools = Vec::new();
        let relb = |cs: &[usize], more: &mut Vec<F>| {
            for &c in cs {
                more.insert(0, F::Atom(Poly::var(c, -1).shift(1), Ob::Never));
                more.insert(0, F::Atom(Poly::var(c, 1), Ob::Never));
            }
        };
        let mut c = (self.close)(&atoms_of(&more), l, ob);
        if c.is_none() {
            rels(l, &mut bools);
            atoms_of(&more).iter().for_each(|p| rels(p, &mut bools));
            relb(&bools, &mut more);
            c = (self.close)(&atoms_of(&more), l, ob);
        }
        // Then the laws of each relation atom's order, and each atom they
        // read as `0` or `1`.
        let (mut lawed, mut later) = (Vec::new(), Vec::new());
        if c.is_none() {
            for &r in &bools {
                let Some(j) = more.iter().position(|h| matches!(h, F::Laws(..))) else {
                    break;
                };
                let F::Laws(o, t) = &more[j] else { break };
                let Some(ps) = laws(o, t, r) else { continue };
                if ps.is_empty() {
                    continue;
                }
                for p in ps.into_iter().rev() {
                    more.insert(0, F::Atom(p, Ob::Never));
                }
                lawed.push((j, r));
            }
            let mut now = Vec::new();
            atoms_of(&more).iter().for_each(|p| rels(p, &mut now));
            later.extend(now.into_iter().filter(|c| !bools.contains(c)));
            relb(&later, &mut more);
            c = (self.close)(&atoms_of(&more), l, ob);
        }
        // Premises with no model prove any goal: a law may leave none, and
        // so may a branch no run takes, such as the wrapping side of a step
        // the loop's bound keeps in range.
        let void = match c {
            None if self.void || !lawed.is_empty() || !congs.is_empty() || !pins.is_empty() => {
                let v = (self.close)(&atoms_of(&more), &Poly::constant(-1), ob);
                v.filter(|v| v.0 == 1).map(|v| v.1)
            }
            _ => None,
        };
        let mut p = match (c, void) {
            (Some(c), _) => arith(c),
            (None, Some(v)) => Pf::Void(v),
            (None, None) => return None,
        };
        for c in later.into_iter().rev() {
            p = Pf::Relb(c, Box::new(p));
        }
        for (j, c) in lawed.into_iter().rev() {
            p = Pf::Law(j, c, Box::new(p));
        }
        for c in bools.into_iter().rev() {
            p = Pf::Relb(c, Box::new(p));
        }
        for step in congs.into_iter().rev() {
            p = match step {
                Step::Idx(g, c, d) => Pf::Cong(g, c, d, Box::new(p)),
                Step::Val(v, left, c, d) => Pf::CongV(v, left, c, d, Box::new(p)),
            };
        }
        for (a, y, n, c, d) in pins.into_iter().rev() {
            p = Pf::Same(a, y, n, c, d, Box::new(p));
        }
        Some(p)
    }

    /// `allI y`, reading each `all` premise at `y` whose range admits it.
    fn all_i(
        &mut self,
        hs: &[F],
        k: usize,
        lo: &Poly,
        hi: &Poly,
        b: &F,
        ob: Ob,
        depth: usize,
    ) -> Option<Pf> {
        let y = self.fresh()?;
        let b = b.inst(k, y)?;
        let start: Vec<F> = [
            F::Atom(geq(y, lo), Ob::Never),
            F::Atom(below(y, hi), Ob::Never),
        ]
        .into_iter()
        .chain(hs.iter().cloned())
        .collect();
        let (hs, steps) = self.alls_at(start, y, ob, false);
        let p = self.prove(&hs, &b, depth - 1)?;
        Some(Pf::AllI(y, Box::new(alls_e(steps, y, p))))
    }

    /// The premises `start` with each `all` premise among them read at `y`
    /// where its range admits it, else (`guarded`) guarded by the range,
    /// and the steps that read them.
    fn alls_at(&self, start: Vec<F>, y: usize, ob: Ob, guarded: bool) -> (Vec<F>, Vec<AllStep>) {
        let mut hs = start.clone();
        let mut steps = Vec::new();
        for (o, h) in start.iter().enumerate() {
            let F::Bind(false, k2, lo2, hi2, b2, _) = h else {
                continue;
            };
            let Some(b2) = b2.inst(*k2, y) else { continue };
            let atoms = atoms_of(&hs);
            let c1 = (self.close)(&atoms, &geq(y, lo2), ob);
            let c2 = (self.close)(&atoms, &below(y, hi2), ob);
            let cs = c1.zip(c2);
            if cs.is_none() && !guarded {
                continue;
            }
            let at = o + hs.len() - start.len();
            let tail = imp(F::Atom(below(y, hi2), Ob::Never), b2.clone());
            let mut next = vec![imp(F::Atom(geq(y, lo2), Ob::Never), tail.clone())];
            next.extend(hs);
            match cs {
                Some(cs) => {
                    steps.push((at, Some(cs)));
                    hs = add_hyp(&b2, &add_hyp(&tail, &next));
                }
                None => {
                    steps.push((at, None));
                    hs = next;
                }
            }
        }
        (hs, steps)
    }

    /// The premises `hs` with each `all` premise over one value `lo` read at
    /// a fresh local that holds `lo`, and the proof steps that read them.
    /// `None` where there is no such premise or no fresh local.
    #[allow(clippy::type_complexity)]
    fn ones(&mut self, hs: &[F], ob: Ob) -> Option<(Vec<F>, Box<dyn FnOnce(Pf) -> Pf>)> {
        let ones: Vec<(usize, Poly)> = (hs.iter().enumerate())
            .filter_map(|(j, h)| match h {
                F::Bind(false, _, lo, hi, _, _)
                    if hi.plus(lo, -1) == Poly::constant(1) && !self.used.contains(h) =>
                {
                    Some((j, lo.clone()))
                }
                _ => None,
            })
            .collect();
        if ones.is_empty() {
            return None;
        }
        let mut cur = hs.to_vec();
        // Each value's local, and the steps in the order they apply.
        let mut lets: Vec<(usize, Poly)> = Vec::new();
        let mut ops: Vec<Result<(usize, Poly, PCert, PCert), (usize, AllStep)>> = Vec::new();
        let n0 = hs.len();
        for (j, lo) in ones {
            let mut next = cur;
            let z = match lets.iter().position(|l| l.1 == lo) {
                Some(i) => lets[i].0,
                None => {
                    let z = self.fresh()?;
                    let atoms = atoms_of(&next);
                    let top = i128::from(i64::MAX);
                    let c = certificate(&atoms, &lo.clone().shift(top + 1), Reach::Linear)?;
                    let d = certificate(&atoms, &lo.scale(-1).shift(top), Reach::Linear)?;
                    let mut with = vec![
                        F::Atom(Poly::var(z, 1).plus(&lo, -1), Ob::Never),
                        F::Atom(lo.plus(&Poly::var(z, 1), -1), Ob::Never),
                    ];
                    with.extend(next);
                    next = with;
                    lets.push((z, lo.clone()));
                    ops.push(Ok((z, lo.clone(), c, d)));
                    z
                }
            };
            // The premise's number now: every premise added since sits before it.
            let at = j + next.len() - n0;
            let F::Bind(_, k, lo2, hi2, b, _) = &next[at] else {
                return None;
            };
            let atoms = atoms_of(&next);
            let c1 = (self.close)(&atoms, &geq(z, lo2), ob)?;
            let c2 = (self.close)(&atoms, &below(z, hi2), ob)?;
            let b = b.inst(*k, z)?;
            let tail = imp(F::Atom(below(z, hi2), Ob::Never), b.clone());
            let mut more = vec![imp(F::Atom(geq(z, lo2), Ob::Never), tail.clone())];
            more.extend(next);
            cur = add_hyp(&b, &add_hyp(&tail, &more));
            ops.push(Err((z, (at, Some((c1, c2))))));
        }
        let wrap = move |mut p: Pf| {
            for op in ops.into_iter().rev() {
                p = match op {
                    Ok((z, lo, c, d)) => Pf::Let(z, lo, c, d, Box::new(p)),
                    Err((z, step)) => alls_e(vec![step], z, p),
                };
            }
            p
        };
        Some((cur, Box::new(wrap)))
    }

    /// A goal under an `any` premise: its witness, a fresh local, read into
    /// each `all` premise, as `any` against `all` refutes.
    fn any_e(&mut self, hs: &[F], g: &F, ob: Ob, depth: usize) -> Option<Pf> {
        if depth == 0 {
            return None;
        }
        for j in 0..hs.len() {
            let F::Bind(true, k2, lo2, hi2, b2, _) = &hs[j] else {
                continue;
            };
            if self.used.contains(&hs[j]) {
                continue;
            }
            let mark = self.next;
            let y = self.fresh()?;
            let Some(b2) = b2.inst(*k2, y) else {
                self.next = mark;
                continue;
            };
            let start: Vec<F> = [
                F::Atom(geq(y, lo2), Ob::Never),
                F::Atom(below(y, hi2), Ob::Never),
            ]
            .into_iter()
            .chain(add_hyp(&b2, hs))
            .collect();
            let (more, steps) = self.alls_at(start, y, ob, true);
            let mark2 = self.next;
            self.used.push(hs[j].clone());
            let found = match self.ones(&more, ob) {
                Some((with, wrap)) => self.prove(&with, g, depth - 1).map(wrap),
                None => None,
            };
            let found = found.or_else(|| {
                self.next = mark2;
                self.prove(&more, g, depth - 1)
            });
            self.used.pop();
            if let Some(p) = found {
                return Some(Pf::AnyE(j, y, Box::new(alls_e(steps, y, p))));
            }
            self.next = mark;
        }
        None
    }

    /// The goal with each `all` premise read at a local an element of a
    /// relation atom of the goal is at, where the premises show its range.
    fn at_goal(&mut self, hs: &[F], l: &Poly, g: &F, ob: Ob, depth: usize) -> Option<Pf> {
        if depth == 0 || !hs.iter().any(|h| matches!(h, F::Bind(false, ..))) {
            return None;
        }
        let mut goal = Vec::new();
        rels(l, &mut goal);
        let mut at = Vec::new();
        for c in goal {
            let Some((_, x, y)) = model::rel_parts(c) else {
                continue;
            };
            for w in [x, y] {
                if let model::Atomic::Read { r: 1, j, .. } = model::atomic(w) {
                    if !at.contains(&j) {
                        at.push(j);
                    }
                }
            }
        }
        for y in at {
            let (more, steps) = self.alls_at(hs.to_vec(), y, ob, false);
            if steps.is_empty() {
                continue;
            }
            // Each instance read is one fewer `all` to read again.
            let n = self.used.len();
            let read = hs.iter().filter(|h| matches!(h, F::Bind(false, ..)));
            self.used.extend(read.cloned().collect::<Vec<_>>());
            let mark = self.next;
            let p = self.prove(&more, g, depth - 1);
            self.used.truncate(n);
            match p {
                Some(p) => return Some(alls_e(steps, y, p)),
                None => self.next = mark,
            }
        }
        None
    }

    /// The goal with each `all` premise over one value, as a guarded
    /// instance leaves one, read at a local that holds the value.
    fn lets(&mut self, hs: &[F], g: &F, ob: Ob, depth: usize) -> Option<Pf> {
        let mark = self.next;
        let (with, wrap) = self.ones(hs, ob)?;
        let n = self.used.len();
        let fresh = hs
            .iter()
            .filter(|h| matches!(h, F::Bind(false, ..)) && !self.used.contains(h));
        self.used.extend(fresh.cloned().collect::<Vec<_>>());
        let p = self.prove(&with, g, depth);
        self.used.truncate(n);
        match p {
            Some(p) => Some(wrap(p)),
            None => {
                self.next = mark;
                None
            }
        }
    }

    /// `cases l` on the guard `0 <= l` of a premise `0 <= l ==> b` that the
    /// atom premises neither show nor refute, as an array write's case on an
    /// element's index leaves.
    /// An atom goal from a premise `h ==> b` whose `b` closes it, with `h`
    /// proved first: a law's clause read backward from what it gives.
    fn back(&mut self, hs: &[F], l: &Poly, depth: usize) -> Option<Pf> {
        for (j, h) in hs.iter().enumerate() {
            let F::Imp(a, b) = h else { continue };
            if has(hs, b) || matches!(&**a, F::Atom(..)) {
                continue;
            }
            let more = add_hyp(b, hs);
            let atoms = atoms_of(&more);
            if !atoms
                .iter()
                .any(|p| p.ts.keys().any(|m| l.ts.contains_key(m)))
            {
                continue;
            }
            let Some(c) = (self.close)(&atoms, l, Ob::Never) else {
                continue;
            };
            let mark = self.next;
            let Some(pa) = self.prove(hs, a, depth) else {
                self.next = mark;
                continue;
            };
            return Some(Pf::ImpE(j, Box::new(pa), Box::new(arith(c))));
        }
        None
    }

    fn split(&mut self, hs: &[F], g: &F, depth: usize) -> Option<Pf> {
        let atoms = atoms_of(hs);
        let not = |l: &Poly| l.scale(-1).shift(-1);
        let open = |l: &Poly| {
            certificate(&atoms, l, Reach::Linear).is_none()
                && certificate(&atoms, &not(l), Reach::Linear).is_none()
        };
        let l = hs.iter().find_map(|h| match h {
            F::Imp(a, _) => match &**a {
                F::Atom(l, _) if open(l) => Some(l.clone()),
                _ => None,
            },
            _ => None,
        })?;
        let mark = self.next;
        let p = self.prove(&add_hyp(&F::Atom(l.clone(), Ob::Never), hs), g, depth);
        // The branches read apart, so each takes its fresh locals from `mark`.
        self.next = mark;
        let q = p.and_then(|p| {
            let q = self.prove(&add_hyp(&F::Atom(not(&l), Ob::Never), hs), g, depth)?;
            Some((p, q))
        });
        let Some((p, q)) = q else {
            self.next = mark;
            return None;
        };
        Some(Pf::Cases(l, Box::new(p), Box::new(q)))
    }

    /// `snoc y` for a local `y` with `hi == y + 1`.
    fn snoc(
        &mut self,
        hs: &[F],
        k: usize,
        lo: &Poly,
        hi: &Poly,
        b: &F,
        depth: usize,
    ) -> Option<Pf> {
        let y = (hi.ts.keys())
            .filter_map(|m| (m.len() == 1).then(|| m[0]))
            .find(|&y| y < model::ATOMS && below(y, hi) == Poly::constant(0))?;
        let b1 = b.inst(k, y)?;
        let rest = F::Bind(
            false,
            k,
            lo.clone(),
            hi.clone().shift(-1),
            Box::new(b.clone()),
            Ob::Never,
        );
        let goal = and(rest, imp(F::Atom(geq(y, lo), Ob::Never), b1));
        Some(Pf::Snoc(y, Box::new(self.prove(hs, &goal, depth)?)))
    }

    /// An `any` goal: its witness from an `any` premise, a local of its
    /// range, or a literal.
    fn any(&mut self, hs: &[F], k: usize, lo: &Poly, hi: &Poly, b: &F, depth: usize) -> Option<Pf> {
        let witness = |s: &mut Self, hs: &[F], y: usize| -> Option<Pf> {
            let b = b.inst(k, y)?;
            let goal = and(
                F::Atom(geq(y, lo), Ob::Never),
                and(F::Atom(below(y, hi), Ob::Never), b),
            );
            Some(Pf::AnyI(y, Box::new(s.prove(hs, &goal, depth - 1)?)))
        };
        for j in 0..hs.len() {
            let F::Bind(true, k2, lo2, hi2, b2, _) = &hs[j] else {
                continue;
            };
            let mark = self.next;
            let Some(y) = self.fresh() else { break };
            let Some(b2) = b2.inst(*k2, y) else {
                self.next = mark;
                continue;
            };
            let more: Vec<F> = [
                F::Atom(geq(y, lo2), Ob::Never),
                F::Atom(below(y, hi2), Ob::Never),
            ]
            .into_iter()
            .chain(add_hyp(&b2, hs))
            .collect();
            if let Some(p) = witness(self, &more, y) {
                return Some(Pf::AnyE(j, y, Box::new(p)));
            }
            self.next = mark;
        }
        let mut locals: Vec<usize> = Vec::new();
        for p in [lo, hi] {
            for m in p.ts.keys() {
                for &c in m {
                    if c < model::ATOMS && !locals.contains(&c) {
                        locals.push(c);
                    }
                }
            }
        }
        // Each local a premise reads an element at, in a relation atom too.
        let mut at = |c: usize| {
            if let model::Atomic::Read { r: 1, j, .. } = model::atomic(c) {
                if !locals.contains(&j) {
                    locals.push(j);
                }
            }
        };
        for p in atoms_of(hs) {
            for &c in p.ts.keys().flatten() {
                match model::rel_parts(c) {
                    Some((_, x, y)) => {
                        at(x);
                        at(y);
                    }
                    None => at(c),
                }
            }
        }
        for y in locals {
            let mark = self.next;
            if let Some(p) = witness(self, hs, y) {
                return Some(p);
            }
            self.next = mark;
        }
        let mark = self.next;
        let y = self.fresh()?;
        for n in 0..4 {
            let more: Vec<F> = [
                F::Atom(eq_p(y, n), Ob::Never),
                F::Atom(eq_p(y, n).scale(-1), Ob::Never),
            ]
            .into_iter()
            .chain(hs.iter().cloned())
            .collect();
            if let Some(p) = witness(self, &more, y) {
                return Some(Pf::Pick(y, n, Box::new(p)));
            }
        }
        self.next = mark;
        None
    }
}

/// `Ex.poly`.
pub(crate) fn ex_poly(e: &Ex) -> Option<Poly> {
    let at = |i: usize, a: &[Ex]| ex_poly(&a[i]);
    match e {
        Ex::Var(x) => (*x < model::ATOMS).then(|| Poly::var(*x, 1)),
        Ex::Lit(v) => Some(Poly::constant(*v)),
        Ex::Len(a) => Some(Poly::var(model::len_at(*a)?, 1)),
        Ex::Get(a, i) => match **i {
            Ex::Var(x) => Some(Poly::var(model::get_at(*a, x)?, 1)),
            Ex::Lit(j) => Some(Poly::var(model::lit_at(*a, j)?, 1)),
            _ => None,
        },
        Ex::Op("Vyrn.Ex.add", a) => Some(at(0, a)?.plus(&at(1, a)?, 1)),
        Ex::Op("Vyrn.Ex.sub", a) => Some(at(0, a)?.plus(&at(1, a)?, -1)),
        Ex::Op("Vyrn.Ex.neg", a) => Some(at(0, a)?.scale(-1)),
        Ex::Op("Vyrn.Ex.mul", a) => at(0, a)?.mul(&at(1, a)?),
        Ex::Fit(_, _, a) => ex_poly(a),
        Ex::Rel(k, a, b) => Some(Poly::var(model::rel_at(*k, word_at(a)?, word_at(b)?)?, 1)),
        _ => None,
    }
}

/// `Ex.wordAt`: the atom whose word `e` is, a local or an element at a
/// local or a literal.
fn word_at(e: &Ex) -> Option<usize> {
    match e {
        Ex::Var(x) => (*x < model::ATOMS).then_some(*x),
        Ex::Get(a, i) => match **i {
            Ex::Var(x) => model::get_at(*a, x),
            Ex::Lit(j) => model::lit_at(*a, j),
            _ => None,
        },
        _ => None,
    }
}

const MIN: i128 = i64::MIN as i128;
const MAX: i128 = i64::MAX as i128;

/// One past a `Vyrn.Word`'s greatest value, `2^64`.
const WORD: i128 = 1 << 64;

/// `range`: `l` within `Int64`.
fn range(l: &Poly, x: Option<usize>) -> F {
    and(
        F::Atom(l.clone().shift(-MIN), Ob::Fits(x)),
        F::Atom(l.scale(-1).shift(MAX), Ob::Fits(x)),
    )
}

/// `window`: `l` within the `m` values from `lo`.
fn window(lo: i128, m: u128, l: &Poly, x: Option<usize>) -> F {
    and(
        F::Atom(l.clone().shift(-lo), Ob::Fits(x)),
        F::Atom(l.scale(-1).shift(lo + m as i128 - 1), Ob::Fits(x)),
    )
}

/// `Ex.fits`, of `e` set to local `x`.
fn fits(e: &Ex, x: Option<usize>) -> F {
    match e {
        Ex::Fit(lo, m, a) => and(
            fits(a, x),
            match ex_poly(a) {
                Some(l) => and(range(&l, x), window(*lo, *m, &l, x)),
                None => ff(Ob::Fits(x)),
            },
        ),
        Ex::Var(_) | Ex::Len(_) => F::Tt,
        Ex::Lit(v) => range(&Poly::constant(*v), x),
        Ex::Get(_, i) => fits(i, x),
        Ex::Rel(_, a, b) => and(fits(a, x), fits(b, x)),
        Ex::Op(op @ ("Vyrn.Ex.add" | "Vyrn.Ex.sub" | "Vyrn.Ex.mul" | "Vyrn.Ex.neg"), a) => {
            let inner = match &a[..] {
                [a] => fits(a, x),
                [a, b] => and(fits(a, x), fits(b, x)),
                _ => return ff(Ob::Fits(x)),
            };
            let own = match ex_poly(&Ex::Op(op, a.clone())) {
                Some(l) => range(&l, x),
                None => ff(Ob::Fits(x)),
            };
            and(inner, own)
        }
        _ => ff(Ob::Fits(x)),
    }
}

/// `divQ`: `q` at each value `x` may take where `d * x` lies within
/// `d - 1` of `l` toward zero.
fn div_q(x: usize, l: &Poly, d: i128, w: (i128, i128), q: &F) -> F {
    let hyp = |p: Poly| F::Atom(p, Ob::Never);
    let dx = Poly::var(x, d);
    let up = imp(
        hyp(l.clone()),
        imp(
            hyp(l.plus(&dx, -1)),
            imp(hyp(dx.clone().shift(d - 1).plus(l, -1)), q.clone()),
        ),
    );
    let down = imp(
        hyp(l.scale(-1).shift(-1)),
        imp(
            hyp(l.plus(&dx, -1).shift(d - 1)),
            imp(hyp(dx.plus(l, -1)), q.clone()),
        ),
    );
    let (lo, hi) = (Poly::constant(w.0), Poly::constant(w.1));
    F::Bind(false, x, lo, hi, Box::new(and(up, down)), Ob::Set)
}

/// `eqQ`: `q` at the value `x` takes where `x` equals `l`.
fn eq_q(x: usize, l: &Poly, w: (i128, i128), q: &F) -> F {
    let hyp = |p: Poly| F::Atom(p, Ob::Never);
    let v = Poly::var(x, 1);
    let b = imp(hyp(v.plus(l, -1)), imp(hyp(l.plus(&v, -1)), q.clone()));
    let (lo, hi) = (Poly::constant(w.0), Poly::constant(w.1));
    F::Bind(false, x, lo, hi, Box::new(b), Ob::Set)
}

/// `Ex.win`: the bounds `[lo, hi)` every value of `e` lies in.
fn win(e: &Ex) -> (i128, i128) {
    match e {
        Ex::Op("Vyrn.Ex.add" | "Vyrn.Ex.sub" | "Vyrn.Ex.mul" | "Vyrn.Ex.neg", _) => (MIN, MAX + 1),
        Ex::Div(a, _) => win(a),
        Ex::Fit(lo, m, _) => {
            let hi = lo + *m as i128;
            match MIN <= *lo && *lo <= 0 && 0 < hi && hi <= WORD {
                true => (*lo, hi),
                false => (MIN, WORD),
            }
        }
        _ => (MIN, WORD),
    }
}

/// `Ex.winT`: the bounds every value of `e` lies in where the locals keep
/// typing `t`.
fn win_t(e: &Ex, t: &Typing) -> (i128, i128) {
    match e {
        Ex::Var(x) => t.slot(*x),
        Ex::Get(a, _) => t.elems(*a),
        Ex::Lit(v) if MIN <= *v && *v <= 0 => (*v, 1),
        Ex::Lit(v) if 0 <= *v && *v < WORD => (0, v + 1),
        Ex::Lit(_) => model::WORD,
        Ex::Op(
            "Vyrn.Ex.lt" | "Vyrn.Ex.le" | "Vyrn.Ex.eq" | "Vyrn.Ex.ne" | "Vyrn.Ex.and"
            | "Vyrn.Ex.or" | "Vyrn.Ex.not",
            _,
        ) => (0, 2),
        Ex::Rel(..) => (0, 2),
        Ex::Div(a, _) => win_t(a, t),
        e => win(e),
    }
}

/// `winSub w v`: `w` within `v`.
fn win_sub(w: (i128, i128), v: (i128, i128)) -> bool {
    v.0 <= w.0 && w.1 <= v.1
}

/// The first write of `ss` whose value may leave its target's bounds under
/// `t`: a slot (`Ok`) or an array (`Err`); `None` where `Stmt.typed` holds.
fn untyped(ss: &[Stmt], t: &Typing) -> Option<Result<usize, usize>> {
    ss.iter().find_map(|s| match s {
        Stmt::Set(x, e) => (!win_sub(win_t(e, t), t.slot(*x))).then_some(Ok(*x)),
        Stmt::Store(a, _, e) | Stmt::Push(a, e) => {
            (!win_sub(win_t(e, t), t.elems(*a))).then_some(Err(*a))
        }
        Stmt::Ite(_, a, b) => untyped(a, t).or_else(|| untyped(b, t)),
        Stmt::Loop { body, .. } | Stmt::Block(body) => untyped(body, t),
        _ => None,
    })
}

/// The typing of `body`'s types that `ss` keeps: each write that may leave
/// its target's bounds drops the target's, until none does.
fn typing(ss: &[Stmt], body: &Body, slots: &Slots) -> Typing {
    let names: Vec<_> = body.names.iter().map(|n| n.ty.clone()).collect();
    let set = changes(ss);
    let mut t = slots.typing(&names, |x| set.contains(&x));
    while let Some(w) = untyped(ss, &t) {
        match w {
            Ok(x) => t.v.retain(|(y, _)| *y != x),
            Err(a) => t.a.retain(|(b, _)| *b != a),
        }
    }
    t
}

/// The locals a binder of `f` binds.
fn bound(f: &F, out: &mut Vec<usize>) {
    match f {
        F::Tt | F::Atom(..) | F::Laws(..) => {}
        F::And(a, b) | F::Imp(a, b) | F::Tru(_, a, b) => {
            bound(a, out);
            bound(b, out);
        }
        F::Bind(_, k, _, _, b, _) => {
            out.push(*k);
            bound(b, out);
        }
    }
}

/// The atoms `t` bounds that `f` reads, in the order met, but a local some
/// binder of `fs` binds and an element at one: a fact of one would keep the
/// binder from naming its value by the local.
fn typed_atoms(f: &F, t: &Typing, binds: &[usize], out: &mut Vec<usize>) {
    let poly = |l: &Poly, out: &mut Vec<usize>| {
        for c in l.ts.keys().flatten() {
            let bounded = match model::atomic(*c) {
                model::Atomic::Local(x) => !binds.contains(&x) && t.v.iter().any(|(y, _)| *y == x),
                // A relation atom is `0` or `1` under any typing.
                model::Atomic::Read { r: 0, j, .. } => j == 1,
                model::Atomic::Read { a, r, j } => {
                    r != 0 && !(r == 1 && binds.contains(&j)) && t.a.iter().any(|(b, _)| *b == a)
                }
            };
            if bounded && !out.contains(c) {
                out.push(*c);
            }
        }
    };
    match f {
        F::Tt | F::Laws(..) => {}
        F::Atom(l, _) => poly(l, out),
        F::And(a, b) | F::Imp(a, b) | F::Tru(_, a, b) => {
            typed_atoms(a, t, binds, out);
            typed_atoms(b, t, binds, out);
        }
        F::Bind(_, _, lo, hi, b, _) => {
            poly(lo, out);
            poly(hi, out);
            typed_atoms(b, t, binds, out);
        }
    }
}

/// `Typing.facts t cs`: each atom of `cs` within its bounds, and a
/// relation atom's laws (`Typing.laws`).
fn facts(t: &Typing, cs: &[usize]) -> Vec<Poly> {
    let mut out = Vec::with_capacity(2 * cs.len());
    for c in cs {
        let (lo, hi) = match model::atomic(*c) {
            model::Atomic::Local(x) => t.slot(x),
            model::Atomic::Read { r: 0, j: 1, .. } => (0, 2),
            model::Atomic::Read { r: 0, .. } => continue,
            model::Atomic::Read { a, .. } => t.elems(a),
        };
        out.push(Poly::var(*c, 1).shift(-lo));
        out.push(Poly::var(*c, -1).shift(hi - 1));
    }
    out
}

/// `Typing.laws ⟨[], [], o, t⟩ c`: where `c` is `r x y` of an order `r`,
/// `r y x` does not hold with it; where `r` is `a` then `b`, `a x y` gives
/// it. `None` where an atom of one is past `usize`.
fn laws(o: &[usize], t: &[(usize, (usize, usize))], c: usize) -> Option<Vec<Poly>> {
    let mut out = Vec::new();
    let (k, x, y) = model::rel_parts(c)?;
    if o.contains(&k) {
        let yx = model::rel_at(k, y, x)?;
        out.push(Poly::var(c, -1).plus(&Poly::var(yx, -1), 1).shift(1));
    }
    for (_, (a, _)) in t.iter().filter(|(t, _)| *t == k) {
        let axy = model::rel_at(*a, x, y)?;
        out.push(Poly::var(c, 1).plus(&Poly::var(axy, -1), 1));
    }
    Some(out)
}

/// `setF`.
fn set_f(x: usize, e: &Ex, q: &F) -> Option<F> {
    if let Some(l) = ex_poly(e) {
        if let Some(q) = q.subst(x, &l) {
            return Some(and(fits(e, Some(x)), q));
        }
        // `cmpF`'s relation: a branch on its value splits on it.
        if let Ex::Rel(_, a, b) = e {
            let (t, f) = ([vec![l.clone().shift(-1)]], [vec![l.scale(-1)]]);
            if let Some(q) = q.resolve(x, &t, &f) {
                return Some(and(and(fits(a, Some(x)), fits(b, Some(x))), q));
            }
        }
        return (x < model::ATOMS && free(&l, x))
            .then(|| and(fits(e, Some(x)), eq_q(x, &l, win(e), q)));
    }
    if let Ex::Div(a, d) = e {
        let la = ex_poly(a)?;
        let ok = x < model::ATOMS && free(&la, x) && *d >= 1 && 2 * q.size(NODES) < NODES;
        return ok.then(|| and(fits(a, Some(x)), div_q(x, &la, i128::from(*d), win(a), q)));
    }
    if let Some(q) = cmp_f(x, e, q) {
        return Some(q);
    }
    // `havoc`: any other value the logic does not read is every value of
    // its window.
    let (lo, hi) = win(e);
    let q = match x < model::ATOMS && 0 <= lo && hi <= 2 {
        true => split(x, q),
        false => q.clone(),
    };
    let (lo, hi) = (Poly::constant(lo), Poly::constant(hi));
    Some(F::Bind(false, x, lo, hi, Box::new(q), Ob::Set))
}

/// `F.split`: each branch on local `x` read as `x >= 1` or `x <= 0`.
fn split(x: usize, q: &F) -> F {
    let s = |f: &F| Box::new(split(x, f));
    match q {
        F::Tru(y, a, b) if *y == x => and(
            imp(F::Atom(Poly::var(x, 1).shift(-1), Ob::Never), split(x, a)),
            imp(F::Atom(Poly::var(x, -1), Ob::Never), split(x, b)),
        ),
        F::Tru(y, a, b) => F::Tru(*y, s(a), s(b)),
        F::And(a, b) => F::And(s(a), s(b)),
        F::Imp(a, b) => F::Imp(s(a), s(b)),
        F::Bind(any, k, lo, hi, b, ob) if *k != x => {
            F::Bind(*any, *k, lo.clone(), hi.clone(), s(b), *ob)
        }
        q => q.clone(),
    }
}

/// `cmpF` on a comparison the logic reads no value of.
fn cmp_f(x: usize, e: &Ex, q: &F) -> Option<F> {
    let Ex::Op(op @ ("Vyrn.Ex.lt" | "Vyrn.Ex.le" | "Vyrn.Ex.eq" | "Vyrn.Ex.ne"), a) = e else {
        return None;
    };
    let (la, lb) = (ex_poly(&a[0])?, ex_poly(&a[1])?);
    let (ab, ba) = (la.plus(&lb, -1), lb.plus(&la, -1));
    let same = || vec![vec![ba.clone(), ab.clone()]];
    let apart = || vec![vec![ab.clone().shift(-1)], vec![ba.clone().shift(-1)]];
    let (t, f) = match *op {
        "Vyrn.Ex.lt" => (vec![vec![ba.clone().shift(-1)]], vec![vec![ab.clone()]]),
        "Vyrn.Ex.le" => (vec![vec![ba.clone()]], vec![vec![ab.clone().shift(-1)]]),
        "Vyrn.Ex.eq" => (same(), apart()),
        _ => (apart(), same()),
    };
    Some(and(
        and(fits(&a[0], Some(x)), fits(&a[1], Some(x))),
        q.resolve(x, &t, &f)?,
    ))
}

#[derive(Clone)]
struct Post {
    next: F,
    brk: F,
    cont: F,
    ret: F,
}

/// The tactic's state over one body: its loops' invariants and where each
/// entry came from.
struct Vc {
    /// The returned value's slot.
    r: usize,
    /// For each loop in source order, the origin of each entry of its
    /// invariant: `None` for the clause's own, `Some(j)` for candidate `j`.
    tags: Vec<Vec<Option<usize>>>,
}

impl Vc {
    /// `wp` over the statements `ss`, whose first loop is loop `base`.
    fn wp_list(&self, ss: &[Stmt], base: usize, q: &Post) -> Option<(F, Vec<F>)> {
        let mut starts = Vec::with_capacity(ss.len());
        let mut at = base;
        for s in ss {
            starts.push(at);
            at += loops(s);
        }
        let mut next = q.next.clone();
        let mut os: Vec<F> = Vec::new();
        for (s, start) in ss.iter().zip(starts).rev() {
            let post = Post { next, ..q.clone() };
            let (qa, oa) = self.wp(s, start, &post)?;
            next = qa;
            os.splice(0..0, oa);
        }
        Some((next, os))
    }

    fn wp(&self, s: &Stmt, base: usize, q: &Post) -> Option<(F, Vec<F>)> {
        Some(match s {
            Stmt::Set(x, e) => (set_f(*x, e, &q.next)?, Vec::new()),
            Stmt::Ite(Ex::Var(x), a, b) => {
                let (qa, mut oa) = self.wp_list(a, base, q)?;
                let (qb, ob) = self.wp_list(b, base + count(a), q)?;
                if qa.size(NODES) + qb.size(NODES) >= NODES {
                    return None;
                }
                oa.extend(ob);
                (F::Tru(*x, Box::new(qa), Box::new(qb)), oa)
            }
            Stmt::Ite(..) => return None,
            Stmt::Loop {
                inv, quants, body, ..
            } => {
                let tags = &self.tags[base];
                let at = |entry: bool| {
                    move |i: usize| Ob::Inv {
                        n: base,
                        entry,
                        cand: tags.get(i).copied().flatten(),
                    }
                };
                let inner = Post {
                    next: conj(inv, quants, at(false)),
                    brk: q.next.clone(),
                    cont: conj(inv, quants, at(false)),
                    ret: q.ret.clone(),
                };
                let (qb, ob) = self.wp_list(body, base + 1, &inner)?;
                let mut os = vec![imp(conj(inv, quants, at(false)), qb)];
                os.extend(ob);
                (conj(inv, quants, at(true)), os)
            }
            Stmt::Block(body) => self.wp_list(body, base, q)?,
            Stmt::Brk => (q.brk.clone(), Vec::new()),
            Stmt::Cont => (q.cont.clone(), Vec::new()),
            Stmt::Ret(e) => (
                and(fits(e, None), q.ret.subst(self.r, &ex_poly(e)?)?),
                Vec::new(),
            ),
            Stmt::Check(c, rule) => (
                and(conj(c, &[], |_| Ob::Check(*rule)), q.next.clone()),
                Vec::new(),
            ),
            Stmt::Store(a, i, e) => {
                let (j, v) = (ex_poly(i)?, ex_poly(e)?);
                let len = Poly::var(model::len_at(*a)?, 1);
                if !clear(&v, *a, true) {
                    return None;
                }
                let index = conj(&[j.clone(), len.plus(&j, -1).shift(-1)], &[], |_| {
                    Ob::Check(Raises::Row(Rule::ArrayIndex))
                });
                let after = q.next.upd(*a, &j, &v, &len)?;
                (
                    and(and(and(fits(i, None), fits(e, None)), index), after),
                    Vec::new(),
                )
            }
            Stmt::Push(a, e) => {
                let v = ex_poly(e)?;
                let len = Poly::var(model::len_at(*a)?, 1);
                if !clear(&v, *a, true) {
                    return None;
                }
                let after = q.next.upd(*a, &len, &v, &len.clone().shift(1))?;
                // A push onto an array of `MAX` elements runs out of the
                // model, so the rest reads a length below it.
                let room = len.scale(-1).shift(9_223_372_036_854_775_806);
                (
                    and(fits(e, None), imp(F::Atom(room, Ob::Never), after)),
                    Vec::new(),
                )
            }
            Stmt::Pop(a) => {
                let len = Poly::var(model::len_at(*a)?, 1);
                let less = len.clone().shift(-1);
                let after = q.next.upd(*a, &less, &Poly::constant(0), &less)?;
                let cases = and(
                    imp(F::Atom(less, Ob::Never), after),
                    imp(F::Atom(len.scale(-1), Ob::Never), q.next.clone()),
                );
                (cases, Vec::new())
            }
            Stmt::Trap => (ff(Ob::Never), Vec::new()),
            Stmt::Assume(ps, qs) => (imp(conj(ps, qs, |_| Ob::Never), q.next.clone()), Vec::new()),
        })
    }
}

fn loops(s: &Stmt) -> usize {
    match s {
        Stmt::Loop { body, .. } => 1 + count(body),
        Stmt::Ite(_, a, b) => count(a) + count(b),
        Stmt::Block(b) => count(b),
        _ => 0,
    }
}

fn count(ss: &[Stmt]) -> usize {
    ss.iter().map(loops).sum()
}

/// One goal: `goal`, an atom or a quantifier, wherever each premise holds.
#[derive(Clone, Debug)]
pub struct Goal {
    hyps: Vec<F>,
    goal: F,
    pub ob: Ob,
}

impl Goal {
    /// The goal's atom premises and its atom; `None` for a quantifier.
    fn atoms(&self) -> Option<(Vec<Poly>, &Poly)> {
        match &self.goal {
            F::Atom(l, _) => Some((atoms_of(&self.hyps), l)),
            _ => None,
        }
    }

    /// The goal's obligations: the goal itself, or under each binder of a
    /// write `setF` binds, at a fresh local from `y` up, each atom or
    /// quantifier it holds, with the premises on the way.
    fn leaves(&self, y: usize) -> Vec<Goal> {
        fn walk(hs: &[F], g: &F, y: usize, out: &mut Vec<Goal>) {
            match g {
                F::Tt => {}
                F::And(a, b) => {
                    walk(hs, a, y, out);
                    walk(hs, b, y, out);
                }
                F::Imp(h, b) => walk(&add_hyp(h, hs), b, y, out),
                // The local the write binds keeps its name where no
                // premise reads it.
                F::Bind(false, k, lo, hi, b, Ob::Set) => {
                    match match hs.iter().all(|h| h.free(*k)) {
                        true => Some((*k, (**b).clone())),
                        false => b.inst(*k, y).map(|b| (y, b)),
                    } {
                        Some((x, b)) => {
                            let mut more = vec![
                                F::Atom(geq(x, lo), Ob::Never),
                                F::Atom(below(x, hi), Ob::Never),
                            ];
                            more.extend(hs.iter().cloned());
                            walk(&more, &b, y + 1, out);
                        }
                        None => out.push(Goal {
                            hyps: hs.to_vec(),
                            goal: g.clone(),
                            ob: Ob::Set,
                        }),
                    }
                }
                F::Atom(_, ob) | F::Bind(.., ob) => out.push(Goal {
                    hyps: hs.to_vec(),
                    goal: g.clone(),
                    ob: *ob,
                }),
                F::Tru(..) | F::Laws(..) => out.push(Goal {
                    hyps: hs.to_vec(),
                    goal: g.clone(),
                    ob: Ob::Never,
                }),
            }
        }
        let mut out = Vec::new();
        walk(&self.hyps, &self.goal, y, &mut out);
        out
    }

    /// A proof of the goal whose atom leaves `close` closes.
    fn proof(&self, close: Close<'_>, r: usize, void: bool) -> Option<Pf> {
        let mut s = Search {
            close,
            next: r + 2 + model::INNER,
            end: r + 2 + model::INNER + model::FRESH,
            fuel: STEPS / 10,
            used: Vec::new(),
            deep: false,
            void,
        };
        if let Some(p) = s.prove(&self.hyps, &self.goal, 8) {
            return Some(p);
        }
        s.next = r + 2 + model::INNER;
        s.fuel = STEPS;
        s.used.clear();
        s.deep = true;
        s.prove(&self.hyps, &self.goal, 8)
    }
}

/// A certificate of `Vyrn.PCert`: each use a multiplier and the premises,
/// by number, whose product it scales.
pub type PCert = Vec<(i128, Vec<usize>)>;

/// What a tactic's certificate may read, weakest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reach {
    /// `omega`: a linear goal from the linear premises.
    Linear,
    /// `ring`: any goal from every premise, each monomial an atom.
    Ring,
    /// `bounds`: as `ring`, and from each product of two linear premises,
    /// which bounds a product of bounded values.
    Bounds,
}

impl Reach {
    fn of(t: &ast::Tactic) -> Option<Reach> {
        match t {
            ast::Tactic::Omega => Some(Reach::Linear),
            ast::Tactic::Ring => Some(Reach::Ring),
            ast::Tactic::Bounds => Some(Reach::Bounds),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Reach::Linear => "omega",
            Reach::Ring => "ring",
            Reach::Bounds => "bounds",
        }
    }

    /// The word a failed proof's sentence gives the search.
    fn kind(self) -> &'static str {
        match self {
            Reach::Linear => "linear",
            Reach::Ring | Reach::Bounds => "polynomial",
        }
    }
}

/// A certificate for `0 <= g` from `0 <= h` for each `h` of `hs`, each use
/// a premise or a product `reach` admits: `g - sum k * p` is a constant at
/// least 0.
pub fn certificate(hs: &[Poly], g: &Poly, reach: Reach) -> Option<PCert> {
    scaled(hs, g, reach)
        .filter(|(mu, _)| *mu == 1)
        .map(|(_, c)| c)
}

/// A certificate for `0 <= mu * g + mu - 1`, `mu >= 1`, as
/// [`certificate`] finds one for `0 <= g`.
fn scaled(hs: &[Poly], g: &Poly, reach: Reach) -> Option<(i128, PCert)> {
    // A search asks the same elimination again on each path that reaches
    // the same premises, and each attempt of a body asks them anew.
    type Key = (Vec<Poly>, Poly, Reach);
    thread_local! {
        static SEEN: std::cell::RefCell<std::collections::HashMap<Key, Option<(i128, PCert)>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let key = (hs.to_vec(), g.clone(), reach);
    if let Some(r) = SEEN.with(|s| s.borrow().get(&key).cloned()) {
        return r;
    }
    let r = eliminated(hs, g, reach);
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() >= 1 << 14 {
            s.clear();
        }
        s.insert(key, r.clone());
    });
    r
}

/// [`scaled`], found anew.
fn eliminated(hs: &[Poly], g: &Poly, reach: Reach) -> Option<(i128, PCert)> {
    let linear = reach == Reach::Linear;
    if linear && !g.linear() {
        return None;
    }
    // A premise stated twice adds only rows to the elimination.
    let first = |i: usize| !hs[..i].contains(&hs[i]);
    let mut ps: Vec<(Vec<usize>, Poly)> = (hs.iter().enumerate())
        .filter(|(i, h)| first(*i) && (!linear || h.linear()))
        .map(|(i, h)| (vec![i], h.clone()))
        .collect();
    if reach == Reach::Bounds {
        // A range's constant near 2^63 squared passes `i128`, and bounds
        // nothing a smaller premise does not.
        let small: Vec<usize> = (0..hs.len())
            .filter(|&i| first(i) && hs[i].linear() && hs[i].c.abs() < 1 << 62)
            .collect();
        // A product helps only where its nonlinear monomials meet those the
        // goal or a premise names, or a product so kept: no other row
        // cancels them, and the n^2 products of n premises are rows every
        // failing search pays for.
        let mut wanted: std::collections::BTreeSet<Vec<usize>> = (hs.iter().chain([g]))
            .flat_map(|p| p.ts.keys())
            .filter(|m| m.len() > 1)
            .cloned()
            .collect();
        let mut products: Vec<(Vec<usize>, Poly)> = Vec::new();
        for (a, &i) in small.iter().enumerate() {
            for &j in &small[a..] {
                if let Some(p) = hs[i].mul(&hs[j]).filter(|p| !p.linear()) {
                    products.push((vec![i, j], p));
                }
            }
        }
        loop {
            let (kept, rest): (Vec<_>, Vec<_>) = products
                .into_iter()
                .partition(|(_, p)| p.ts.keys().any(|m| m.len() > 1 && wanted.contains(m)));
            if kept.is_empty() {
                break;
            }
            for (_, p) in &kept {
                wanted.extend(p.ts.keys().filter(|m| m.len() > 1).cloned());
            }
            ps.extend(kept);
            products = rest;
        }
    }
    combine(&ps, g)
}

/// A multiplier `mu >= 1` for `g` and multipliers at least 0 for the
/// products `ps`, each the premises it names and its polynomial, with
/// `mu * g + mu - 1 - sum k * p` a constant at least 0.
fn combine(ps: &[(Vec<usize>, Poly)], g: &Poly) -> Option<(i128, PCert)> {
    let cols: Vec<&Vec<usize>> = (ps.iter().flat_map(|p| p.1.ts.keys()))
        .chain(g.ts.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let row = |p: &Poly, k: i128| -> Option<Row> {
        let ts = (cols.iter())
            .map(|m| p.ts.get(*m).copied().unwrap_or(0).checked_mul(k))
            .collect::<Option<Vec<_>>>()?;
        Some(Row {
            ts,
            c: p.c.checked_mul(k)?,
        })
    };
    let closes = |mu: i128, ks: &[i128]| {
        let r = (ks.iter().zip(ps)).fold(g.scale(mu).shift(mu - 1), |r, (k, p)| match *k {
            0 => r,
            k => r.plus(&p.1, -k),
        });
        r.ts.is_empty() && r.c >= 0
    };
    let found = |ks: Vec<i128>| -> PCert {
        (ks.into_iter().zip(ps))
            .filter(|(k, _)| *k > 0)
            .map(|(k, p)| (k, p.0.clone()))
            .collect()
    };
    let none = vec![0; ps.len()];
    if closes(1, &none) {
        return Some((1, found(none)));
    }
    // The ranges' constants near 2^63 swamp an elimination that needs
    // none of them, so it tries the premises without them first.
    let small = |h: &Poly| h.c.abs() < 1 << 62;
    let search = |keep: &dyn Fn(&Poly) -> bool| -> Option<(i128, Vec<i128>)> {
        let used: Vec<usize> = (0..ps.len()).filter(|&i| keep(&ps[i].1)).collect();
        let mut rows = (used.iter().map(|&i| row(&ps[i].1, 1))).collect::<Option<Vec<_>>>()?;
        let mut negated = row(g, -1)?;
        negated.c = negated.c.checked_sub(1)?;
        rows.push(negated);
        // The simplex answers at once where no refutation exists; the
        // elimination stays for the rows whose numbers overflow it.
        let why = match vyrn_prove::farkas::refute(&rows) {
            Some(found) => found?,
            None => omega::refute_fewest(&rows)?,
        };
        // A refutation that skips the negated goal (mu = 0) is one of the
        // premises alone, which `closes` admits only for a constant goal.
        // Where the goal's multiplier `mu` divides no premise's, the
        // certificate closes `mu - 1` past `mu` times the goal, which
        // `scale` reads: an integer goal is then at least 0.
        let mu = match *why.last()? {
            0 => 1,
            mu => mu,
        };
        if mu < 0 {
            return None;
        }
        let d = (why.iter()).fold(mu.unsigned_abs(), |d, k| gcd(d, k.unsigned_abs()));
        let d = i128::try_from(d).ok()?;
        let mut ks = vec![0; ps.len()];
        for (&i, k) in used.iter().zip(&why) {
            ks[i] = k / d;
        }
        closes(mu / d, &ks).then_some((mu / d, ks))
    };
    // A refutation the goal takes part in reads only premises linked to
    // its terms through shared terms; the premises alone the caller refutes
    // with a constant goal, which links every premise.
    let mut linked: Vec<bool> = vec![g.ts.is_empty(); ps.len()];
    let mut terms: std::collections::BTreeSet<&Vec<usize>> = g.ts.keys().collect();
    let mut grew = !g.ts.is_empty();
    while grew {
        grew = false;
        for (i, p) in ps.iter().enumerate() {
            if !linked[i] && p.1.ts.keys().any(|m| terms.contains(m)) {
                linked[i] = true;
                terms.extend(p.1.ts.keys());
                grew = true;
            }
        }
    }
    let at = |p: &Poly| {
        ps.iter()
            .position(|q| std::ptr::eq(&q.1, p))
            .is_some_and(|i| linked[i])
    };
    let (mu, ks) = search(&|p| small(p) && at(p)).or_else(|| search(&at))?;
    Some((mu, found(ks)))
}

fn gcd(a: u128, b: u128) -> u128 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// The run-time checks of `body` its proof covers, where `cases` prove it
/// ([`cases`]): every kept row the model reads as a check, which the proof
/// shows never fails, so the emitter runs none of them.
pub fn covered(body: &Body, types: &Types, cases: &[ProofCase]) -> Vec<Site> {
    if !body.lambdas.is_empty() || self::cases(body, types, cases).is_err() {
        return Vec::new();
    }
    (rows(&body.stmts))
        .filter_map(|(s, _)| match s {
            St::Check(c) if c.runs() && model::reads(&c.guard) => Some(c.site),
            _ => None,
        })
        .collect()
}

/// Marks each kept check of `body` at a site of `covered` proved, and
/// returns each with its guard.
pub fn mark(body: &mut Body, covered: &[Site]) -> Vec<(Site, Guard)> {
    fn walk(ss: &mut [St], covered: &[Site], out: &mut Vec<(Site, Guard)>) {
        for s in ss {
            if let St::Check(c) = s {
                if c.runs() && covered.contains(&c.site) {
                    c.verdict = Verdict::Proved;
                    c.why = Why::default();
                    out.push((c.site, c.guard.clone()));
                }
            }
            for l in s.lists_mut() {
                walk(l, covered, out);
            }
        }
    }
    let mut out = Vec::new();
    if !covered.is_empty() {
        walk(&mut body.stmts, covered, &mut out);
    }
    out
}

/// Whether the logic kernel accepts the proof [`prove`] finds for `body`,
/// whose record types `types` declares.
pub fn closes(body: &Body, types: &Types) -> bool {
    let Ok(slots) = Slots::of(body, types) else {
        return false;
    };
    if model::prog(body, &slots).is_err() {
        return false;
    }
    let _p = vyrn_frontend::prof::phase("vcgen");
    matches!(with_logic(|lg| prove(lg, body, &slots)), Some(Ok(())))
}

/// Whether the logic kernel accepts a proof of the rows a pass removed
/// from `body`, each check a build runs assumed ([`model::removed`]).
pub fn removed(body: &Body, types: &Types, contracts: &model::Contracts) -> bool {
    let Ok(slots) = Slots::of(body, types) else {
        return false;
    };
    let contract = model::Contract {
        contracts,
        shows: contracts,
        types,
        oblige: false,
    };
    let model = |wraps: model::Wraps| {
        model::removed(body, &slots, wraps, Some(contract))
            .ok()
            .map(Some)
    };
    // What fails for another reason may still prove with each operation
    // wrapping: the side where one has room states a bound.
    [false, true]
        .into_iter()
        .any(|every| fitting(body, &slots, every, model) == Some(true))
}

/// Whether the logic kernel proves the model `model` makes of `body` for the
/// operations it reads as they wrap, `every` one or as few as it can:
/// `Some(true)` also where it makes none to prove, and `None` where the model
/// cannot read the body or the proof is past a cap.
///
/// Most bodies show each operation fits. One that does not tries again with
/// those it does not show fit wrapping, as the wasm does, until each left
/// does: a wrapping operation splits the paths past it in two. A failure of
/// another kind ends the search, as few of those prove with more wrapping.
fn fitting(
    body: &Body,
    slots: &Slots,
    every: bool,
    model: impl Fn(model::Wraps) -> Option<Option<Vec<Stmt>>>,
) -> Option<bool> {
    let _p = vyrn_frontend::prof::phase("vcgen");
    let linear = |hs: &[Poly], l: &Poly, _: Ob| scaled(hs, l, Reach::Linear);
    let close = |g: &Goal| g.proof(&linear, slots.r, true).ok_or(());
    let mut wide = match every {
        true => (0..slots.r).collect(),
        false => std::collections::BTreeSet::new(),
    };
    loop {
        let Some(ss) = model(model::Wraps(&wide))? else {
            return Some(true);
        };
        let Err(failed) = with_logic(|lg| prove_by(lg, body, slots, ss, &close, true))? else {
            return Some(true);
        };
        let known = wide.len();
        for (g, _) in &failed {
            match g.ob {
                Ob::Fits(Some(x)) => wide.insert(x),
                _ => return Some(false),
            };
        }
        if wide.len() == known {
            return Some(false);
        }
    }
}

/// Whether the logic kernel proves `body` shows those of `shows` it must
/// ([`model::obligations`]), under what `contracts` gives it:
/// `Some(true)` where it proves them or there are none, `None` where the
/// model cannot read the body or the proof is past a cap.
pub fn obliged(
    body: &Body,
    types: &Types,
    contracts: &model::Contracts,
    shows: &model::Contracts,
) -> Option<bool> {
    let slots = Slots::of(body, types).ok()?;
    fitting(body, &slots, false, |wraps| {
        model::obligations(body, &slots, wraps, contracts, shows, types).ok()
    })
}

/// std/logic's export of `Vyrn.toy_sound` and `Vyrn.Toy.refute`, as the
/// image of it the kernel checked. Loaded only for a body `vcgen` reads.
static TOY: &[u8] = include_bytes!("../../vyrn-logic/logic/toy.image");

/// Runs `f` over std/logic's export, loaded once per process.
fn with_logic<T>(f: impl FnOnce(&mut Logic) -> T) -> T {
    static LOGIC: std::sync::OnceLock<std::sync::Mutex<Logic>> = std::sync::OnceLock::new();
    let logic = LOGIC.get_or_init(|| {
        let logic = Logic::from_image(TOY).expect("toy.image is an image vyrn_logic::image wrote");
        std::sync::Mutex::new(logic)
    });
    f(&mut logic
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// What [`prove`] answers: each goal with its certificate, or the first goal
/// none closes.
pub type Proved = Result<(), Goal>;

/// Proves that `body` never traps from an entry its parameters' clauses
/// admit, through the logic kernel: the goals `vcgen` names, each closed by
/// a certificate, and `Vyrn.toy_sound` checked over the model. `Err` holds
/// the first goal no certificate closes; `None` where the body is outside
/// the toy fragment or the kernel refuses the proof.
pub fn prove(lg: &mut Logic, body: &Body, slots: &Slots) -> Option<Proved> {
    let ss = model::prog(body, slots).ok()?;
    let linear = |hs: &[Poly], l: &Poly, _: Ob| scaled(hs, l, Reach::Linear);
    let close = |g: &Goal| g.proof(&linear, slots.r, false).ok_or(());
    match prove_by(lg, body, slots, ss, &close, false)? {
        Ok(()) => Some(Ok(())),
        Err(mut e) => Some(Err(e.swap_remove(0).0)),
    }
}

/// [`prove`] with each goal closed by `close`; `whole` as [`candidates`] reads
/// it. A proof that fails names the first goal that does, or where `whole`
/// each operation that does not fit up to the first other goal.
fn prove_by<E>(
    lg: &mut Logic,
    body: &Body,
    slots: &Slots,
    ss: Vec<Stmt>,
    close: &dyn Fn(&Goal) -> Result<Pf, E>,
    whole: bool,
) -> Option<Result<(), Vec<(Goal, E)>>> {
    let pre = precondition(body, slots)?;
    let post = model::post(body, slots).ok()?;
    let r = slots.r;
    // Most bodies close without the typing's facts, whose premises cost each
    // certificate's search; a body that does not tries again with them.
    // It goes on past a goal that fails where `past` says so, and returns each
    // that does.
    let attempt = |t: &Typing, only: Only, past: &dyn Fn(Ob) -> bool| {
        let mut cands: Vec<Vec<Poly>> = Vec::new();
        candidates(
            &ss,
            &pre,
            whole,
            &mut Vec::new(),
            &mut Vec::new(),
            None,
            &mut cands,
        );
        let mut spare = true;
        let ((goals, cs), ss) = loop {
            let mut annotated = ss.clone();
            annotate(&mut annotated, &cands, &mut 0);
            let vc = Vc {
                r,
                tags: tags_of(&ss, &cands),
            };
            let (goals, cs) = goals(&vc, &annotated, &pre, &post, t, only)?;
            // Dropping candidates leaves every other goal, so a round with
            // more of those than a whole proof may have ends the search.
            let kept = |g: &&Goal| !matches!(g.ob, Ob::Inv { cand: Some(_), .. });
            if whole && (goals.len() > SEARCHED || goals.iter().filter(kept).count() > GOALS) {
                return None;
            }
            let mut dropped = false;
            for g in goals.iter().flat_map(|g| g.leaves(r + 2)) {
                if let Ob::Inv {
                    n, cand: Some(j), ..
                } = g.ob
                {
                    let closed = g.atoms().and_then(|(hs, l)| {
                        let void = || certificate(&hs, &Poly::constant(-1), Reach::Ring);
                        certificate(&hs, l, Reach::Ring).or_else(|| whole.then(void).flatten())
                    });
                    if closed.is_none() && !cands[n][j].ts.is_empty() {
                        cands[n][j] = Poly::constant(0);
                        dropped = true;
                    }
                }
            }
            // Each invariant is a goal wherever a turn ends. Past the cap one
            // that the others imply goes: they keep what it says.
            if whole && !dropped && spare && goals.len() > GOALS {
                spare = false;
                cands.iter_mut().for_each(|c| dropped |= independent(c));
            }
            if !dropped {
                break ((goals, cs), annotated);
            }
        };
        // The kernel reads the certificates as one list, whose depth its
        // check recurses through: a body with more goals is left to the walk.
        if whole && goals.len() > GOALS {
            return None;
        }
        let mut pfs = Vec::with_capacity(goals.len());
        let mut failed = Vec::new();
        for g in &goals {
            match close(g) {
                Ok(p) => pfs.push(p),
                Err(e) => {
                    failed.push((g.clone(), e));
                    if !past(g.ob) {
                        break;
                    }
                }
            }
        }
        Some(if failed.is_empty() {
            Ok((ss, cs, pfs))
        } else {
            Err(failed)
        })
    };
    // A proof that reads no fact needs no typing, whose check the kernel
    // would run for nothing: the empty typing holds of every state.
    let none = Typing::default();
    // A body that does not tries again with the facts of the atoms its
    // failed goals state, then of those they read, so the goals that closed
    // keep few premises, and then with every fact.
    let (ss, cs, pfs, t) = match attempt(&none, Only::Atoms(&[]), &|_| true)? {
        Ok((ss, cs, pfs)) => (ss, cs, pfs, none),
        Err(failed) => {
            let t = typing(&ss, body, slots);
            let goals: Vec<F> = failed.iter().map(|(g, _)| g.goal.clone()).collect();
            let read: Vec<F> = (failed.iter())
                .flat_map(|(g, _)| g.hyps.iter().chain([&g.goal]))
                .cloned()
                .collect();
            let tries = [Only::Read(&goals), Only::Read(&read), Only::All];
            let mut last = None;
            let mut found = None;
            for only in tries {
                // A caller reads which operations do not fit, unless
                // anything else fails.
                let fits = |ob| whole && matches!((only, ob), (Only::All, Ob::Fits(_)));
                match attempt(&t, only, &fits)? {
                    Ok(r) => {
                        found = Some(r);
                        break;
                    }
                    Err(e) => last = Some(e),
                }
            }
            match (found, last) {
                (Some((ss, cs, pfs)), _) => (ss, cs, pfs, t),
                (None, Some(e)) => return Some(Err(e)),
                (None, None) => return None,
            }
        }
    };
    lg.scoped(|lg| {
        let p = model::term(lg, &ss);
        let pre_t = lg.conj(&pre, &[]);
        let post = lg.conj(&[], &post);
        let pfs: Vec<_> = pfs.iter().map(|q| pf_term(lg, q)).collect();
        let ty = lg.k("Vyrn.Pf", 0);
        let pfs = lg.list(ty, &pfs);
        let rn = lg.nat(r as u64);
        let yes = lg.refl_true();
        let (tt, cs) = (lg.typing(&t), lg.nats(&cs));
        let proof = lg.app("Vyrn.toy_sound", 0, &[tt, cs, rn, p, pre_t, post, pfs, yes]);
        let ty = lg.triple(r, tt, p, pre_t, post);
        lg.check(ty, proof).ok().map(|()| Ok(()))
    })
}

/// The `Vyrn.Pf` of `p`.
fn pf_term(lg: &mut Logic, p: &Pf) -> vyrn_logic::ExprId {
    let n = |lg: &mut Logic, x: usize| lg.nat(x as u64);
    match p {
        Pf::Arith(c) => {
            let c = lg.pcert(c);
            lg.app("Vyrn.Pf.arith", 0, &[c])
        }
        Pf::Scale(k, c) => {
            let (k, c) = (n(lg, *k), lg.pcert(c));
            lg.app("Vyrn.Pf.scale", 0, &[k, c])
        }
        Pf::Void(c) => {
            let c = lg.pcert(c);
            lg.app("Vyrn.Pf.void", 0, &[c])
        }
        Pf::Relb(c, a) => {
            let (c, a) = (n(lg, *c), pf_term(lg, a));
            lg.app("Vyrn.Pf.relb", 0, &[c, a])
        }
        Pf::Law(j, c, a) => {
            let (j, c, a) = (n(lg, *j), n(lg, *c), pf_term(lg, a));
            lg.app("Vyrn.Pf.law", 0, &[j, c, a])
        }
        Pf::Cases(l, a, b) => {
            let l = lg.poly(l);
            let (a, b) = (pf_term(lg, a), pf_term(lg, b));
            lg.app("Vyrn.Pf.cases", 0, &[l, a, b])
        }
        Pf::Tt => lg.k("Vyrn.Pf.tt", 0),
        Pf::AndI(a, b) => {
            let (a, b) = (pf_term(lg, a), pf_term(lg, b));
            lg.app("Vyrn.Pf.andI", 0, &[a, b])
        }
        Pf::ImpI(a) => {
            let a = pf_term(lg, a);
            lg.app("Vyrn.Pf.impI", 0, &[a])
        }
        Pf::AllI(y, a) | Pf::Snoc(y, a) | Pf::AnyI(y, a) => {
            let head = match p {
                Pf::AllI(..) => "Vyrn.Pf.allI",
                Pf::Snoc(..) => "Vyrn.Pf.snoc",
                _ => "Vyrn.Pf.anyI",
            };
            let (y, a) = (n(lg, *y), pf_term(lg, a));
            lg.app(head, 0, &[y, a])
        }
        Pf::AllE(j, y, a) | Pf::AnyE(j, y, a) => {
            let head = match p {
                Pf::AllE(..) => "Vyrn.Pf.allE",
                _ => "Vyrn.Pf.anyE",
            };
            let (j, y, a) = (n(lg, *j), n(lg, *y), pf_term(lg, a));
            lg.app(head, 0, &[j, y, a])
        }
        Pf::ImpE(j, a, b) => {
            let (j, a, b) = (n(lg, *j), pf_term(lg, a), pf_term(lg, b));
            lg.app("Vyrn.Pf.impE", 0, &[j, a, b])
        }
        Pf::Pick(y, k, a) => {
            let (y, k, a) = (n(lg, *y), n(lg, *k), pf_term(lg, a));
            lg.app("Vyrn.Pf.pick", 0, &[y, k, a])
        }
        Pf::Let(y, l, c, d, q) => {
            let (y, l) = (n(lg, *y), lg.poly(l));
            let (c, d, q) = (lg.pcert(c), lg.pcert(d), pf_term(lg, q));
            lg.app("Vyrn.Pf.letP", 0, &[y, l, c, d, q])
        }
        Pf::Same(a, y, k, c, d, q) => {
            let (a, y, k) = (n(lg, *a), n(lg, *y), n(lg, *k));
            let (c, d, q) = (lg.pcert(c), lg.pcert(d), pf_term(lg, q));
            lg.app("Vyrn.Pf.same", 0, &[a, y, k, c, d, q])
        }
        Pf::Cong(g, c, d, q) => {
            let parts = [g.k, g.a, g.y, g.z, g.w].map(|x| n(lg, x));
            let (el, left) = (lg.bool(g.el), lg.bool(g.left));
            let (c, d, q) = (lg.pcert(c), lg.pcert(d), pf_term(lg, q));
            let args = [parts.as_slice(), &[el, left, c, d, q]].concat();
            lg.app("Vyrn.Pf.cong", 0, &args)
        }
        Pf::CongV(v, left, c, d, q) => {
            let parts = v.map(|x| n(lg, x));
            let left = lg.bool(*left);
            let (c, d, q) = (lg.pcert(c), lg.pcert(d), pf_term(lg, q));
            let args = [parts.as_slice(), &[left, c, d, q]].concat();
            lg.app("Vyrn.Pf.congv", 0, &args)
        }
    }
}

/// Each loop's clause line in source order, `None` for a loop with no clause.
fn lines(ss: &[Stmt]) -> Vec<Option<usize>> {
    let mut out = Vec::new();
    fn walk(ss: &[Stmt], out: &mut Vec<Option<usize>>) {
        for s in ss {
            match s {
                Stmt::Loop { body, line, .. } => {
                    out.push(*line);
                    walk(body, out);
                }
                Stmt::Ite(_, a, b) => {
                    walk(a, out);
                    walk(b, out);
                }
                Stmt::Block(b) => walk(b, out),
                _ => {}
            }
        }
    }
    walk(ss, &mut out);
    out
}

/// The tactics of a goal no case names. `bounds` reads every certificate
/// `omega` reads, so `omega` runs first only because it is faster.
const DEFAULT: &[ast::Tactic] = &[ast::Tactic::Omega, ast::Tactic::Bounds];

/// Proves `body` as [`prove`] does, each goal closed by the first of the
/// tactics of the `case` its name names that closes it, the rest by
/// [`DEFAULT`], and the logic kernel checking the whole. `Err` holds why it
/// is not proved, for the refusal.
pub fn cases(body: &Body, types: &Types, cases: &[ProofCase]) -> Result<(), String> {
    let unfit = |why| format!("`vcgen` reads no body with {why}");
    let slots = Slots::of(body, types).map_err(unfit)?;
    let ss = model::prog(body, &slots).map_err(unfit)?;
    let named = |n: &str| (cases.iter()).find(|c| c.name == n);
    let all: Vec<String> = {
        let pre = (precondition(body, &slots))
            .ok_or("`vcgen` reads no clause outside the toy fragment")?;
        let vc = Vc {
            r: slots.r,
            tags: tags_of(&ss, &vec![Vec::new(); count(&ss)]),
        };
        let post = model::post(body, &slots)
            .map_err(|why| format!("`vcgen` reads no clause with {why}"))?;
        let t = typing(&ss, body, &slots);
        let (gs, _) = goals(&vc, &ss, &pre, &post, &t, Only::All)
            .ok_or("`vcgen` reads no condition but a comparison")?;
        let loops = lines(&ss);
        let mut names: Vec<String> = Vec::new();
        for g in gs.iter().flat_map(|g| g.leaves(slots.r + 2)) {
            let n = g.ob.name(&loops);
            if !names.contains(&n) {
                names.push(n);
            }
        }
        names
    };
    if let Some(c) = cases.iter().find(|c| !all.contains(&c.name)) {
        return Err(format!(
            "no obligation is named `{}`; the body's are {}",
            c.name,
            all.iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let r = slots.r;
    let loops = lines(&ss);
    let reaches = |name: &str| -> Result<Vec<Reach>, String> {
        let tactics = (named(name).map(|c| &c.tactics[..]))
            .filter(|t| !t.is_empty())
            .unwrap_or(DEFAULT);
        (tactics.iter().map(Reach::of))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                format!(
                    "`{name}` is a goal of arithmetic, which `omega`, `ring` and `bounds` close"
                )
            })
    };
    // Each atom is closed by the tactics of its own obligation's case.
    let by_case = |hs: &[Poly], l: &Poly, ob: Ob| {
        let tried = reaches(&ob.name(&loops)).ok()?;
        (tried.iter()).find_map(|reach| scaled(hs, l, *reach))
    };
    let close = |g: &Goal| -> Result<Pf, String> {
        let leaves = g.leaves(r + 2);
        for leaf in &leaves {
            reaches(&leaf.ob.name(&loops))?;
        }
        if let Some(p) = g.proof(&by_case, r, false) {
            return Ok(p);
        }
        let failed = (leaves.iter())
            .find(|leaf| leaf.proof(&by_case, r, false).is_none())
            .unwrap_or(g);
        let name = failed.ob.name(&loops);
        let tried = reaches(&name)?;
        let reach = tried.iter().copied().max().unwrap_or(Reach::Linear);
        let words: Vec<&str> = tried.iter().map(|r| r.word()).collect();
        Err(format!(
            "`{}` finds no {} proof of `{name}`, at the goal `{}`",
            words.join("; "),
            reach.kind(),
            said(failed, body, &slots)
        ))
    };
    let out = with_logic(|lg| prove_by(lg, body, &slots, ss, &close, false));
    match out {
        Some(Ok(())) => Ok(()),
        Some(Err(mut e)) => Err(e.swap_remove(0).1),
        None => Err("the logic kernel refuses the proof `vcgen` built".into()),
    }
}

/// `g` in Vyrn: its premises, then `|-` and its conclusion, each `l >= 0`
/// over the body's names.
fn said(g: &Goal, body: &Body, slots: &Slots) -> String {
    let r = slots.r;
    let spoken = |x: usize| (body.spoken(vyrn_frontend::core::Name(x as u32))).into_owned();
    let local = |x: usize| match (body.names.get(x), slots.owner(x)) {
        (Some(_), _) => spoken(x),
        (None, Some((n, f))) if n == r => format!("value.{f}"),
        (None, Some((n, f))) => match slots.length_part(x) {
            Some(l) => format!("{}.{f}.{l}", spoken(n)),
            None => format!("{}.{f}", spoken(n)),
        },
        (None, None) if x == r => "value".to_string(),
        (None, None) if x == r + 1 => "k".to_string(),
        (None, None) if x == slots.test() => "any value".to_string(),
        (None, None) if x < r => slots.clause_name(x).map_or(format!("y{x}"), str::to_string),
        (None, None) => format!("y{}", x - r - 1),
    };
    // An element of array `a` at `j`: of a field's array, the field of the
    // record there.
    let elem = |a: usize, j: String| match slots.list_owner(a) {
        Some((n, f)) => format!("{}[{j}].{f}", spoken(n)),
        None => format!("{}[{j}]", local(a)),
    };
    // An element of an array of arrays is the length of the inner array at
    // `j`.
    let ty = |x: usize| body.names.get(x).map(|n| &n.ty);
    let inner = |a: usize, at: String| {
        let part = match ty(a)
            .and_then(|t| t.array_of())
            .is_some_and(|t| t.is_string())
        {
            true => vyrn_frontend::prelude::BYTE_LENGTH,
            false => vyrn_frontend::prelude::LENGTH,
        };
        format!("{}[{at}].{part}", local(a))
    };
    // A local; the slot of a name of an array holds the length of the
    // element of an array of arrays it took.
    let scalar = |x: usize| match ty(x) {
        Some(t) if t.is_string() => format!("{}.byteLength", local(x)),
        Some(t) if t.array_of().is_some() => format!("{}.length", local(x)),
        _ => local(x),
    };
    let elem_at = |a: usize, at: String| match slots.nested(a) {
        Some(_) => inner(a, at),
        None => elem(a, at),
    };
    let length = |a: usize| match slots.list_owner(a) {
        Some((n, f)) if n != a => format!("{}.{f}.length", spoken(n)),
        _ if body.names.get(a).is_some_and(|n| n.ty.is_string()) => {
            format!("{}.byteLength", local(a))
        }
        _ => format!("{}.length", local(a)),
    };
    let word = |c: usize| match model::atomic(c) {
        model::Atomic::Local(x) => scalar(x),
        model::Atomic::Read { a, r: 1, j } => elem_at(a, local(j)),
        model::Atomic::Read { a, j, .. } => elem_at(a, j.to_string()),
    };
    let name = |c: usize| match (model::rel_parts(c), model::atomic(c)) {
        (Some((k, x, y)), _) => format!("rel{k}({}, {})", word(x), word(y)),
        (None, a) => match a {
            model::Atomic::Local(x) => scalar(x),
            model::Atomic::Read { a, r: 0, .. } => length(a),
            model::Atomic::Read { a, r: 1, j } => elem_at(a, local(j)),
            model::Atomic::Read { a, j, .. } => elem_at(a, j.to_string()),
        },
    };
    let terms = |l: &Poly| {
        let mut out = String::new();
        for (m, k) in &l.ts {
            let sign = match (out.is_empty(), *k < 0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            let m: Vec<String> = m.iter().map(|x| name(*x)).collect();
            let m = m.join(" * ");
            match k.abs() {
                1 => out += &format!("{sign}{m}"),
                a => out += &format!("{sign}{a} * {m}"),
            }
        }
        out
    };
    let sum = |l: &Poly| match (terms(l), l.c) {
        (out, c) if out.is_empty() => format!("{c}"),
        (out, 0) => out,
        (out, c) if c < 0 => format!("{out} - {}", -c),
        (out, c) => format!("{out} + {c}"),
    };
    let lin = |l: &Poly| {
        let out = terms(l);
        match (out.is_empty(), l.c) {
            (true, c) => format!("{c} >= 0"),
            (false, 0) => format!("{out} >= 0"),
            (false, c) if c < 0 => format!("{out} >= {}", -c),
            (false, c) => format!("{out} + {c} >= 0"),
        }
    };
    type Say<'a> = &'a dyn Fn(&Poly) -> String;
    fn said_f(f: &F, lin: Say, sum: Say, local: &dyn Fn(usize) -> String) -> String {
        let say = |f| said_f(f, lin, sum, local);
        match f {
            F::Tt => "true".into(),
            F::Atom(l, _) => lin(l),
            F::And(a, b) if matches!(**b, F::Tt) => say(a),
            F::And(a, b) => format!("{} && {}", say(a), say(b)),
            F::Imp(a, b) => format!("({} ==> {})", say(a), say(b)),
            F::Tru(x, ..) => local(*x),
            F::Laws(..) => "the orders' laws".into(),
            F::Bind(any, k, lo, hi, b, _) => format!(
                "{}({} in {}..{}, {})",
                if *any { "any" } else { "all" },
                local(*k),
                sum(lo),
                sum(hi),
                say(b)
            ),
        }
    }
    let hyps: Vec<String> = (g.hyps.iter())
        .filter(|h| {
            !matches!(
                h,
                F::Imp(..) | F::Tru(..) | F::Laws(..) | F::Atom(_, Ob::Typed)
            )
        })
        .map(|h| said_f(h, &lin, &sum, &local))
        .collect();
    format!(
        "{} |- {}",
        hyps.join(", "),
        said_f(&g.goal, &lin, &sum, &local)
    )
}

/// The goals of `ss` from `pre`, in `Vyrn.goalsAll`'s order; `None` where a
/// statement is outside what `Vyrn.wp` covers.
/// The goals of `ss` from `pre` to `post`, each with the facts typing `t`
/// gives of the atoms `only` names, or of every atom they read, as
/// premises, and those atoms, as `Toy.check` states them.
fn goals(
    vc: &Vc,
    ss: &[Stmt],
    pre: &[Poly],
    post: &[model::Quant],
    t: &Typing,
    only: Only,
) -> Option<(Vec<Goal>, Vec<usize>)> {
    let q = Post {
        next: ff(Ob::Never),
        brk: ff(Ob::Never),
        cont: ff(Ob::Never),
        ret: conj(&[], post, |_| Ob::Check(Raises::Result)),
    };
    let (q, os) = vc.wp_list(ss, 0, &q)?;
    let fs: Vec<F> = std::iter::once(imp(conj(pre, &[], |_| Ob::Never), q))
        .chain(os)
        .collect();
    let mut binds = Vec::new();
    for f in &fs {
        bound(f, &mut binds);
    }
    let mut cs = Vec::new();
    let read = match only {
        Only::Atoms(only) => {
            cs.extend_from_slice(only);
            &[][..]
        }
        Only::Read(fs) => fs,
        Only::All => &fs[..],
    };
    for f in read {
        typed_atoms(f, t, &binds, &mut cs);
    }
    let laws = F::Laws(t.o.clone(), t.t.clone());
    let typed = and(laws, conj(&facts(t, &cs), &[], |_| Ob::Typed));
    let mut out = Vec::new();
    let mut left = PREMISES;
    for f in fs {
        imp(typed.clone(), f).goals(&[], &mut out, &mut left)?;
    }
    Some((out, cs))
}

/// Which atoms' typing facts [`goals`] gives every goal.
#[derive(Clone, Copy)]
enum Only<'a> {
    /// These atoms'.
    Atoms(&'a [usize]),
    /// Those these formulas read.
    Read(&'a [F]),
    /// Those any goal reads.
    All,
}

/// What every entry of `body` holds: its parameters' clauses.
fn precondition(body: &Body, slots: &Slots) -> Option<Vec<Poly>> {
    let promised = (body.promises.iter())
        .filter(|(n, _)| body.params.contains(n))
        .flat_map(|(_, p)| &p.atoms);
    let lins = (body.assumes.iter().chain(promised))
        .map(|a| model::atom_polys(a, slots))
        .collect::<Option<Vec<_>>>()?;
    // A model array is a list, which may be longer than `Int64` counts; a
    // Vyrn array is not, so every entry holds each length in `0..=MAX`.
    let lengths = (body.params.iter())
        .filter(|p| slots.list(p.index()))
        .map(|p| {
            let len = Poly::var(model::len_at(p.index())?, 1);
            Some([len.clone(), len.scale(-1).shift(MAX)])
        });
    let lengths = lengths.collect::<Option<Vec<_>>>()?;
    let tags = body.params.iter().flat_map(|p| slots.facts(p.index()));
    Some([lins.concat(), lengths.concat(), tags.collect()].concat())
}

/// Each loop's candidates, in source order: the precondition, and the
/// value each store before the loop in its list gives a local, a literal
/// or an array's length, while neither is written. Where `whole`, also the
/// facts the walk holds at the head and a copy of another local that the
/// loop writes neither side of. `outer` is the enclosing loop's candidates,
/// where `whole`. A proof's invariants state what it needs,
/// and its verdict must not rest on the walk's inferred facts.
fn candidates(
    ss: &[Stmt],
    pre: &[Poly],
    whole: bool,
    before: &mut Vec<(usize, Poly)>,
    known: &mut Vec<Poly>,
    outer: Option<&[Poly]>,
    cands: &mut Vec<Vec<Poly>>,
) {
    let forget = |before: &mut Vec<(usize, Poly)>, written: &[usize]| {
        before.retain(|(y, p)| !written.iter().any(|w| w == y || p.reads(*w)));
    };
    // Each test's comparison where it holds and where it fails.
    let mut tests: Vec<(usize, [Vec<Poly>; 2])> = Vec::new();
    for s in ss {
        match s {
            Stmt::Set(x, e) => {
                tests.retain(|(t, f)| t != x && !f.iter().flatten().any(|p| p.reads(*x)));
                if let Some(f) = comparison(e) {
                    tests.push((*x, f));
                }
                forget(before, &[*x]);
                known.retain(|l| !l.reads(*x));
                let p = match e {
                    Ex::Fit(_, _, e) if matches!(**e, Ex::Len(_)) => ex_poly(e),
                    Ex::Lit(c) => Some(Poly::constant(*c)),
                    Ex::Len(a) => model::len_at(*a).map(|l| Poly::var(l, 1)),
                    Ex::Var(y) if whole && *y < model::ATOMS && y != x => Some(Poly::var(*y, 1)),
                    Ex::Op("Vyrn.Ex.add" | "Vyrn.Ex.sub", _) if whole => {
                        ex_poly(e).filter(|p| !p.reads(*x))
                    }
                    _ => None,
                };
                before.extend(p.map(|p| (*x, p)));
            }
            Stmt::Push(a, _) | Stmt::Pop(a) => {
                let len: Vec<usize> = model::len_at(*a).into_iter().collect();
                forget(before, &len);
                known.retain(|l| !len.iter().any(|w| l.reads(*w)));
            }
            Stmt::Loop {
                inv, body, heads, ..
            } => {
                let written = changes(body);
                let stays = |l: &Poly| !written.iter().any(|w| l.reads(*w));
                let mut c: Vec<Poly> = pre.to_vec();
                let mut pairs: Vec<Poly> = Vec::new();
                if whole {
                    c.extend(heads.iter().cloned());
                    // Two arrays a loop grows or shrinks, or two locals it
                    // writes that held known values before it, may keep in
                    // step: each order of a pair is a candidate.
                    let mut lens: Vec<usize> = (written.iter().copied())
                        .filter(|w| *w >= model::ATOMS || before.iter().any(|(x, _)| x == w))
                        .collect();
                    lens.sort_unstable();
                    lens.dedup();
                    for (i, x) in lens.iter().enumerate() {
                        for y in &lens[i + 1..] {
                            let d = Poly::var(*x, 1).plus(&Poly::var(*y, 1), -1);
                            pairs.extend([d.scale(-1), d]);
                        }
                    }
                    c.extend(pairs.iter().cloned());
                    // A local each turn gives a value lengths bound stays far
                    // from wrapping.
                    let given = (written.iter())
                        .filter(|w| **w < model::ATOMS && before.iter().any(|(x, _)| x == *w));
                    c.extend(
                        given.map(|w| Poly::var(*w, -1).shift(i128::from(crate::facts::EXACT))),
                    );
                    // A turn that a test let in moves what the test compares
                    // by one, so the test's bound holds past it by one less.
                    let moved = |l: &Poly| !l.ts.is_empty() && !stays(l);
                    c.extend(guards(body).into_iter().map(|l| l.shift(1)).filter(moved));
                    // A fact an earlier loop left over what this loop never
                    // writes holds at every turn of it.
                    c.extend(known.iter().filter(|l| stays(l)).cloned());
                    match outer {
                        // One over what the loop writes may still hold at
                        // each turn, kept by what the turn assumes: Houdini
                        // tries it, outside other loops.
                        None => c.extend(known.iter().filter(|l| !stays(l)).cloned()),
                        // This loop's exit forgets every fact its invariant
                        // does not state, and the enclosing loop shows its
                        // own again past it: each that this loop does not
                        // write is tried here, also where the enclosing
                        // body wrote its names first, as a `for` steps its
                        // index before its body.
                        Some(outer) => c.extend(outer.iter().filter(|l| stays(l)).cloned()),
                    }
                }
                // A value read from locals is a candidate only where the loop
                // writes none of them. Where it writes the name it was given
                // to, the name may still only grow from it, or only shrink.
                let kept = |(_, v): &&(usize, Poly)| {
                    let copy = v.ts.keys().any(|m| m.iter().any(|y| *y < model::ATOMS));
                    !copy || stays(v)
                };
                for (x, v) in before.iter().filter(kept) {
                    c.push(Poly::var(*x, 1).plus(v, -1));
                    c.push(Poly::var(*x, -1).plus(v, 1));
                }
                // An entry the loop already keeps is no candidate: the
                // invariant would state it twice.
                c.retain(|l| !inv.contains(l));
                let mut seen = Vec::with_capacity(c.len());
                c.retain(|l| match seen.contains(l) {
                    true => false,
                    false => {
                        seen.push(l.clone());
                        true
                    }
                });
                // What the loop leaves: the walk's facts at its head, what it
                // kept in step and the test that ends it, which the next
                // loop's turns keep where it writes none of them.
                if whole {
                    known.retain(|l| stays(l));
                    for l in heads.iter().cloned().chain(pairs).chain(exit(body)) {
                        if !known.contains(&l) {
                            known.push(l);
                        }
                    }
                }
                let at = cands.len();
                cands.push(Vec::new());
                let (mut b, mut k) = (Vec::new(), Vec::new());
                let outer = whole.then_some(&c[..]);
                candidates(body, pre, whole, &mut b, &mut k, outer, cands);
                cands[at] = c;
                forget(before, &written);
            }
            Stmt::Ite(test, a, b) => {
                let mut arm = |ss: &[Stmt]| {
                    let (mut b, mut k) = (before.clone(), known.clone());
                    candidates(ss, pre, whole, &mut b, &mut k, outer, cands);
                    (b, k)
                };
                let (yes, no) = (arm(a), arm(b));
                let mut written = changes(a);
                written.extend(changes(b));
                // Past a test one side of which never falls through, the
                // other side's comparison holds, spelled over what the
                // locals it reads were given.
                let past = match (s, whole) {
                    (Stmt::Ite(Ex::Var(u), a, b), true) => (tests.iter())
                        .find(|(t, _)| t == u)
                        .and_then(|(_, [yes, no])| match (diverges(a), diverges(b)) {
                            (true, false) => Some(no.clone()),
                            (false, true) => Some(yes.clone()),
                            _ => None,
                        }),
                    _ => None,
                };
                for mut p in past.into_iter().flatten() {
                    for (x, v) in before.iter().rev() {
                        if p.reads(*x) {
                            p = match p.subst(*x, v) {
                                Some(q) => q,
                                None => break,
                            };
                        }
                    }
                    if !written.iter().any(|w| p.reads(*w)) && !known.contains(&p) {
                        known.push(p);
                    }
                }
                forget(before, &written);
                known.retain(|l| !written.iter().any(|w| l.reads(*w)));
                if let (Ex::Var(t), true) = (test, whole) {
                    // A comparison's local is no part of a fact: `cmpF` reads
                    // a branch on it only where nothing else does.
                    let compared = tests.iter().any(|(x, _)| x == t);
                    if !compared && !written.contains(t) {
                        known.extend(tested(*t, &yes, &no));
                    }
                }
            }
            Stmt::Block(b) => candidates(b, pre, whole, before, known, outer, cands),
            // What a body assumes on its way, a callee's result clause or an
            // entry fact its callers show, is known where it is assumed.
            Stmt::Assume(ps, _) if whole => {
                for p in ps.iter().filter(|p| !p.ts.is_empty()) {
                    if !known.contains(p) {
                        known.push(p.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

/// The facts comparison `e` gives where it holds and where it fails; an
/// inequality gives none where it holds, as no conjunction states it.
fn comparison(e: &Ex) -> Option<[Vec<Poly>; 2]> {
    let Ex::Op(op, a) = e else {
        return None;
    };
    let (la, lb) = (ex_poly(a.first()?)?, ex_poly(a.get(1)?)?);
    let lt = |x: &Poly, y: &Poly| y.plus(x, -1).shift(-1);
    let le = |x: &Poly, y: &Poly| y.plus(x, -1);
    match *op {
        "Vyrn.Ex.lt" => Some([vec![lt(&la, &lb)], vec![le(&lb, &la)]]),
        "Vyrn.Ex.le" => Some([vec![le(&la, &lb)], vec![lt(&lb, &la)]]),
        "Vyrn.Ex.eq" => Some([vec![le(&la, &lb), le(&lb, &la)], Vec::new()]),
        "Vyrn.Ex.ne" => Some([Vec::new(), vec![le(&la, &lb), le(&lb, &la)]]),
        _ => None,
    }
}

/// Whether `ss` never falls through: it ends in a return, a jump, a trap or
/// an assumption no run passes.
fn diverges(ss: &[Stmt]) -> bool {
    match ss.last() {
        Some(Stmt::Ret(_) | Stmt::Brk | Stmt::Cont | Stmt::Trap) => true,
        Some(Stmt::Assume(ps, _)) => ps.iter().any(|p| p.ts.is_empty() && p.c < 0),
        Some(Stmt::Block(b)) => diverges(b),
        Some(Stmt::Ite(_, a, b)) => diverges(a) && diverges(b),
        _ => false,
    }
}

/// The least values the arms of a branch on `t`, a Bool, leave a local both
/// give one: `x >= c` where `t` holds is `x >= c * t` past the branch, as
/// long as `x` is at least zero where it does not, with the window of `t`
/// that reads it back. Each arm is the values
/// [`candidates`] knows at its end and the facts.
fn tested(
    t: usize,
    (yes, facts): &(Vec<(usize, Poly)>, Vec<Poly>),
    (no, _): &(Vec<(usize, Poly)>, Vec<Poly>),
) -> Vec<Poly> {
    let given = yes.iter().filter(|(x, _)| no.iter().any(|(y, _)| x == y));
    let mut out: Vec<Poly> = given
        .flat_map(|(x, v)| {
            facts.iter().filter_map(move |l| {
                let least = l.c < 0 && l.ts == v.ts && v.c == 0;
                least.then(|| Poly::var(*x, 1).plus(&Poly::var(t, 1), l.c))
            })
        })
        .collect();
    if !out.is_empty() {
        out.extend([Poly::var(t, 1), Poly::var(t, -1).shift(1)]);
    }
    out
}

/// Makes each of a loop's candidates `c` that the others imply the constant
/// zero, a dropped one, the later first, and answers whether it dropped any.
fn independent(c: &mut [Poly]) -> bool {
    let mut dropped = false;
    for j in (0..c.len())
        .rev()
        .filter(|j| !c[*j].ts.is_empty())
        .collect::<Vec<_>>()
    {
        let l = std::mem::replace(&mut c[j], Poly::constant(0));
        match certificate(c, &l, Reach::Linear) {
            Some(_) => dropped = true,
            None => c[j] = l,
        }
    }
    dropped
}

/// The comparisons a turn of loop body `body` passes before its first way
/// out, each where it holds.
fn guards(body: &[Stmt]) -> Vec<Poly> {
    fn walk(ss: &[Stmt], out: &mut Vec<Poly>) -> bool {
        ss.iter().any(|s| match s {
            Stmt::Set(_, e) => {
                out.extend(comparison(e).into_iter().flat_map(|[yes, _]| yes));
                false
            }
            Stmt::Block(b) => walk(b, out),
            Stmt::Ite(_, a, b) => {
                let (a, b) = (walk(a, out), walk(b, out));
                a || b
            }
            Stmt::Loop { .. } | Stmt::Brk | Stmt::Ret(_) => true,
            _ => false,
        })
    }
    let mut out = Vec::new();
    walk(body, &mut out);
    out
}

/// Where loop body `body` opens with a test that breaks out where it fails,
/// the comparison that holds once it does.
fn exit(body: &[Stmt]) -> Option<Poly> {
    let [Stmt::Set(t, Ex::Op(op @ ("Vyrn.Ex.lt" | "Vyrn.Ex.le"), a)), Stmt::Ite(Ex::Var(u), yes, no), ..] =
        body
    else {
        return None;
    };
    if t != u || !yes.is_empty() || !matches!(no[..], [Stmt::Brk]) {
        return None;
    }
    let (la, lb) = (ex_poly(&a[0])?, ex_poly(&a[1])?);
    match *op {
        "Vyrn.Ex.lt" => Some(la.plus(&lb, -1)),
        "Vyrn.Ex.le" => Some(la.plus(&lb, -1).shift(-1)),
        _ => None,
    }
}

/// The locals and the lengths `ss` may write.
fn changes(ss: &[Stmt]) -> Vec<usize> {
    let mut out = Vec::new();
    for s in ss {
        match s {
            Stmt::Set(x, _) => out.push(*x),
            Stmt::Push(a, _) | Stmt::Pop(a) => out.extend(model::len_at(*a)),
            Stmt::Loop { body, .. } | Stmt::Block(body) => out.extend(changes(body)),
            Stmt::Ite(_, a, b) => {
                out.extend(changes(a));
                out.extend(changes(b));
            }
            _ => {}
        }
    }
    out
}

/// Appends each loop's live candidates to its invariant.
fn annotate(ss: &mut [Stmt], cands: &[Vec<Poly>], n: &mut usize) {
    for s in ss {
        match s {
            Stmt::Loop { inv, body, .. } => {
                inv.extend(cands[*n].iter().filter(|l| !l.ts.is_empty()).cloned());
                *n += 1;
                annotate(body, cands, n);
            }
            Stmt::Ite(_, a, b) => {
                annotate(a, cands, n);
                annotate(b, cands, n);
            }
            Stmt::Block(b) => annotate(b, cands, n),
            _ => {}
        }
    }
}

/// For each loop of the unannotated `ss`, the origin of each entry of its
/// annotated invariant.
fn tags_of(ss: &[Stmt], cands: &[Vec<Poly>]) -> Vec<Vec<Option<usize>>> {
    let mut own = Vec::new();
    fn walk(ss: &[Stmt], own: &mut Vec<usize>) {
        for s in ss {
            match s {
                Stmt::Loop { inv, body, .. } => {
                    own.push(inv.len());
                    walk(body, own);
                }
                Stmt::Ite(_, a, b) => {
                    walk(a, own);
                    walk(b, own);
                }
                Stmt::Block(b) => walk(b, own),
                _ => {}
            }
        }
    }
    walk(ss, &mut own);
    (own.iter().zip(cands))
        .map(|(k, c)| {
            let live = (c.iter().enumerate()).filter(|(_, l)| !l.ts.is_empty());
            std::iter::repeat_n(None, *k)
                .chain(live.map(|(j, _)| Some(j)))
                .collect()
        })
        .collect()
}

/// How a run of statements ends, as `Vyrn.Stmt.run` decides it: where
/// control goes, a trap (at a check of the rule it names, `None` for a trap
/// row), or out of fuel.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Next,
    Brk,
    Cont,
    Ret(i128),
    Trap(Option<Raises>),
    Out,
}

/// The value of `e` at the locals `env` with every array empty, as
/// `Vyrn.Env.zero` holds them: a `Vyrn.Word`, so an operation wraps into
/// `Int64` and a `fit` into its window.
fn eval(e: &Ex, env: &[i128]) -> i128 {
    let at = |i: usize, a: &[Ex]| eval(&a[i], env);
    // `Vyrn.Word.wrap` reads its value modulo `2^64`, as `as i64` does.
    let wrap = |v: i64| i128::from(v);
    let truth = |v: i128| v != 0;
    match e {
        Ex::Var(x) => env[*x],
        Ex::Lit(v) => *v,
        Ex::Len(_) | Ex::Get(..) | Ex::Rel(..) | Ex::Call(..) => 0,
        Ex::Div(a, d) => eval(a, env) / i128::from(*d),
        Ex::Fit(lo, m, a) => {
            let m = *m as i128;
            (eval(a, env) - lo).rem_euclid(m) + lo
        }
        Ex::Op(op, a) => match *op {
            "Vyrn.Ex.add" => wrap((at(0, a) as i64).wrapping_add(at(1, a) as i64)),
            "Vyrn.Ex.sub" => wrap((at(0, a) as i64).wrapping_sub(at(1, a) as i64)),
            "Vyrn.Ex.mul" => wrap((at(0, a) as i64).wrapping_mul(at(1, a) as i64)),
            "Vyrn.Ex.neg" => wrap((at(0, a) as i64).wrapping_neg()),
            "Vyrn.Ex.lt" => i128::from(at(0, a) < at(1, a)),
            "Vyrn.Ex.le" => i128::from(at(0, a) <= at(1, a)),
            "Vyrn.Ex.eq" => i128::from(at(0, a) == at(1, a)),
            "Vyrn.Ex.ne" => i128::from(at(0, a) != at(1, a)),
            "Vyrn.Ex.and" => i128::from(truth(at(0, a)) && truth(at(1, a))),
            "Vyrn.Ex.or" => i128::from(truth(at(0, a)) || truth(at(1, a))),
            _ => i128::from(!truth(at(0, a))),
        },
    }
}

fn holds(ls: &[Poly], env: &[i128]) -> bool {
    ls.iter().all(|l| l.eval(env).is_some_and(|v| v >= 0))
}

/// The run of `ss` from `env` with `fuel` turns, as `Vyrn.Stmt.run` takes
/// them; a check of a rule `skip` names passes.
fn run(ss: &[Stmt], env: &mut Vec<i128>, fuel: u64, skip: Option<Raises>) -> End {
    for s in ss {
        let end = match s {
            Stmt::Set(x, e) => {
                env[*x] = eval(e, env);
                End::Next
            }
            Stmt::Ite(c, a, b) => match eval(c, env) != 0 {
                true => run(a, env, fuel, skip),
                false => run(b, env, fuel, skip),
            },
            Stmt::Loop { body, .. } => {
                let mut f = fuel;
                loop {
                    let Some(g) = f.checked_sub(1) else {
                        break End::Out;
                    };
                    f = g;
                    match run(body, env, f, skip) {
                        End::Brk => break End::Next,
                        End::Next | End::Cont => {}
                        other => break other,
                    }
                }
            }
            Stmt::Block(b) => run(b, env, fuel, skip),
            Stmt::Brk => End::Brk,
            Stmt::Cont => End::Cont,
            Stmt::Ret(e) => End::Ret(eval(e, env)),
            Stmt::Check(c, rule) => match holds(c, env) || skip == Some(*rule) {
                true => End::Next,
                false => End::Trap(Some(*rule)),
            },
            Stmt::Trap => End::Trap(None),
            // The sampled run holds every array empty; a write leaves that state.
            Stmt::Store(..) | Stmt::Push(..) => End::Out,
            Stmt::Pop(_) => End::Next,
            // A sampled run reads no callee's value.
            Stmt::Assume(..) => End::Out,
        };
        if end != End::Next {
            return end;
        }
    }
    End::Next
}

/// The turns a sampled run may take.
const FUEL: u64 = 200;

/// The most argument lists [`refute`] tries.
const SAMPLES: usize = 256;

/// A call that breaks a body's result clause: its arguments as Vyrn spells
/// them, the value it returns past the failed check, and the check's line.
#[derive(Debug)]
pub struct Refuted {
    pub args: Vec<String>,
    pub value: i128,
    pub line: usize,
}

/// A call of `body` from arguments its parameters' clauses admit whose
/// return breaks the result clause, found by running sampled arguments and
/// confirmed by the logic kernel's check of `Vyrn.Toy.refute`; `None` where
/// no sample breaks it, or the body is outside the toy fragment.
pub fn refute(body: &Body, types: &Types) -> Option<Refuted> {
    let slots = Slots::of(body, types).ok()?;
    let ss = model::prog(body, &slots).ok()?;
    let pre = precondition(body, &slots)?;
    let (params, choices): (Vec<usize>, Vec<Vec<i64>>) = (body.params.iter())
        .flat_map(|p| slots.choices(p.index(), &body.names[p.index()].ty, &|y| values(y, &pre)))
        .unzip();
    let total = choices.iter().map(Vec::len).product::<usize>();
    for n in 0..total.min(SAMPLES) {
        let mut code = n;
        let args: Vec<(usize, i64)> = (params.iter().zip(&choices))
            .map(|(&x, c)| {
                let v = c[code % c.len()];
                code /= c.len();
                (x, v)
            })
            .collect();
        let mut env = vec![0; slots.bound()];
        for (x, v) in &args {
            env[*x] = i128::from(*v);
        }
        if !holds(&pre, &env) {
            continue;
        }
        let start = env.clone();
        if run(&ss, &mut env, FUEL, None) != End::Trap(Some(Raises::Result)) {
            continue;
        }
        let mut past = start;
        let End::Ret(value) = run(&ss, &mut past, FUEL, Some(Raises::Result)) else {
            continue;
        };
        let line = failed(&body.stmts)?;
        let at = |x: usize| args.iter().find(|a| a.0 == x).map_or(0, |a| a.1);
        let shown = (body.params.iter())
            .map(|p| slots.spell(p.index(), &body.names[p.index()].ty, &at))
            .collect();
        // The run refutes the triple from every state, which needs no typing.
        let t = Typing::default();
        return confirm(&ss, &pre, slots.r, &t, &args).then_some(Refuted {
            args: shown,
            value,
            line,
        });
    }
    None
}

/// The line of the first result check of `ss`.
fn failed(ss: &[vyrn_frontend::core::St]) -> Option<usize> {
    vyrn_frontend::core::rows(ss).find_map(|(s, _)| match s {
        vyrn_frontend::core::St::Check(c) if c.rule == Raises::Result => Some(c.site.line),
        _ => None,
    })
}

/// The sampled values of local `x`: small ones, and each bound a premise of
/// `pre` that reads `x` alone states, with its neighbours.
fn values(x: usize, pre: &[Poly]) -> Vec<i64> {
    let mut out = vec![0, 1, 2, 3, -1, 10];
    for l in pre {
        let Some((m, &k)) = l.ts.iter().next().filter(|_| l.ts.len() == 1) else {
            continue;
        };
        if m[..] != [x] {
            continue;
        }
        let edge = -l.c / k;
        for v in [edge - 1, edge, edge + 1] {
            if let Ok(v) = i64::try_from(v) {
                out.push(v);
            }
        }
    }
    let mut seen = Vec::new();
    out.retain(|v| {
        !seen.contains(v) && {
            seen.push(*v);
            true
        }
    });
    out
}

/// Whether the logic kernel accepts `Vyrn.Toy.refute` for the run of `ss`
/// from `args`.
fn confirm(ss: &[Stmt], pre: &[Poly], r: usize, t: &Typing, args: &[(usize, i64)]) -> bool {
    with_logic(|lg| {
        lg.scoped(|lg| {
            let p = model::term(lg, ss);
            let pre = lg.polys(pre);
            let post = lg.k("Vyrn.F.tt", 0);
            let (tt, s) = (lg.typing(t), lg.args(args));
            let f = lg.nat(FUEL);
            let t = lg.k("Vyrn.Trap.check", 0);
            let (ctl, env) = (lg.k("Vyrn.Ctl", 0), lg.k("Vyrn.Env", 0));
            let pair = lg.app("Prod", 2, &[ctl, env]);
            let trap = lg.app("Vyrn.Outcome.trap", 0, &[pair, t]);
            let outcome = lg.app("Vyrn.Outcome", 0, &[pair]);
            let hrun = lg.refl(outcome, trap);
            let yes = lg.refl_true();
            let rn = lg.nat(r as u64);
            let proof = lg.app(
                "Vyrn.Toy.refute",
                0,
                &[tt, rn, p, pre, post, s, f, t, hrun, yes, yes],
            );
            let pre = lg.app("Vyrn.F.conj", 0, &[pre]);
            let triple = lg.triple(r, tt, p, pre, post);
            let not = lg.app("Not", 0, &[triple]);
            lg.check(not, proof).is_ok()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(c: i128, ts: &[i128]) -> Poly {
        (ts.iter().enumerate()).fold(Poly::constant(c), |p, (x, k)| p.plus(&Poly::var(x, *k), 1))
    }

    #[test]
    fn a_bound_from_the_guard_and_a_clause_closes_a_sum() {
        let hs = [
            lin(-1, &[1, 0, -1]),
            lin(0, &[0, 0, 1]),
            lin(0, &[0, 1]),
            lin(999, &[-1]),
            lin(0, &[1]),
            lin(0, &[1, 0, -1]),
            lin(MAX, &[0, 0, -2]),
            lin(-MIN, &[0, 0, 2]),
            lin(0, &[0, 1, -2]),
            lin(0, &[0, -1, 2]),
        ];
        let g = lin(MAX - 1, &[0, 0, -1, 0, 0]);
        let ks = certificate(&hs, &g, Reach::Linear).expect("a certificate");
        assert_eq!(ks[0], (1, vec![0]));
    }

    /// `s == i * i` gives `s + 2 * i + 1 == (i + 1) * (i + 1)` by normal
    /// form, which `ring` reads and `omega` does not.
    #[test]
    fn ring_closes_a_square_from_its_premise_and_omega_does_not() {
        let (s, i) = (Poly::var(0, 1), Poly::var(1, 1));
        let sq = i.mul(&i).expect("small");
        let next = i.clone().shift(1);
        let g = s
            .plus(&i, 2)
            .shift(1)
            .plus(&next.mul(&next).expect("small"), -1);
        let hs = [s.plus(&sq, -1), sq.plus(&s, -1)];
        assert_eq!(certificate(&hs, &g, Reach::Ring), Some(vec![(1, vec![0])]));
        assert_eq!(certificate(&hs, &g, Reach::Linear), None);
    }

    #[test]
    fn bounds_keeps_a_sum_of_odd_numbers_within_int64() {
        let (s, i, n) = (Poly::var(0, 1), Poly::var(1, 1), Poly::var(2, 1));
        let sq = i.mul(&i).expect("small");
        let max = Poly::constant(i64::MAX.into());
        let hs = [
            n.plus(&i, -1).shift(-1),
            i.clone(),
            s.clone(),
            n.scale(-1).shift(999),
            n.clone(),
            sq.plus(&s, -1),
            s.plus(&sq, -1),
            n.plus(&i, -1),
            i.clone(),
        ];
        let g = max.plus(&s, -1).plus(&i, -2);
        assert!(certificate(&hs, &g, Reach::Bounds).is_some());
    }
}
