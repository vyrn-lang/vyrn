//! Claims about values as terms of the logic: sides, products, quantifiers.

use super::*;

impl<'a> Walk<'a> {
    // Claims: propositions of a state, written once over a local state and
    // read at each state the walk reaches.

    /// The value of atom `c` of a claim at `s`, where `binds` are the values
    /// of its bound locals.
    fn claim_atom(&mut self, c: usize, s: &State, binds: &[(usize, Val)]) -> Res<Val> {
        if let Some((k, x, y)) = model::rel_parts(c) {
            let (x, y) = (self.claim_atom(x, s, binds)?, self.claim_atom(y, s, binds)?);
            return Some(self.related(k, &x, &y));
        }
        let local = |w: &mut Self, x: usize| -> Res<Val> {
            match binds.iter().rev().find(|b| b.0 == x) {
                Some((_, v)) => Some(v.clone()),
                None => Some(s.words[w.slot(x)?].clone()),
            }
        };
        match model::atomic(c) {
            Atomic::Local(x) => local(self, x),
            Atomic::Read { a, r, j } => {
                let a = s.arrays[self.array(a)?];
                Some(match r {
                    0 => self.count(a),
                    1 => {
                        let j = local(self, j)?;
                        self.read(a, &j)
                    }
                    _ => {
                        let j = self.num(j as u128);
                        self.read(a, &j)
                    }
                })
            }
        }
    }

    /// `0 <= p` of a claim, as what it takes away at most what it adds.
    pub(super) fn sides(&mut self, p: &Poly, s: &State, binds: &[(usize, Val)]) -> Res<(Val, Val)> {
        let mut out = [None, None];
        let mut add = |w: &mut Self, k: i128, v: Option<Val>| {
            let at = usize::from(k > 0);
            let k = k.unsigned_abs();
            let term = match v {
                None => w.num(k),
                Some(v) if k == 1 => v,
                Some(v) => {
                    let k = w.num(k);
                    w.times(&k, &v)?
                }
            };
            out[at] = Some(match out[at].take() {
                None => term,
                Some(sum) => w.plus(&sum, &term),
            });
            Some(())
        };
        for (m, k) in &p.ts {
            let mut v: Option<Val> = None;
            for c in m {
                let x = self.claim_atom(*c, s, binds)?;
                v = Some(match v {
                    None => x,
                    Some(v) => self.times(&v, &x)?,
                });
            }
            add(self, *k, v)?;
        }
        if p.c != 0 {
            add(self, p.c, None)?;
        }
        let [low, high] = out;
        let low = low.unwrap_or_else(|| self.num(0));
        let high = high.unwrap_or_else(|| self.num(0));
        Some((low, high))
    }

    /// The conjunction of `ps` ending in `rest`.
    pub(super) fn conj(&mut self, ps: &[ExprId], rest: ExprId) -> ExprId {
        ps.iter().rev().fold(rest, |r, p| self.both(*p, r))
    }

    fn polys(&mut self, ls: &[Poly], s: &State, b: &[(usize, Val)]) -> Res<Vec<ExprId>> {
        (ls.iter())
            .map(|p| {
                let (l, h) = self.sides(p, s, b)?;
                Some(self.le(l.e, h.e))
            })
            .collect()
    }

    /// The value of polynomial `p` of a claim, bound for a bound's sake.
    pub(super) fn bound(&mut self, p: &Poly, s: &State, binds: &[(usize, Val)]) -> Res<Val> {
        let (low, high) = self.sides(p, s, binds)?;
        Some(match *low.poly == Poly::constant(0) {
            true => high,
            false => self.minus(&high, &low),
        })
    }

    /// The body of `q` at `s`, its own locals and `binds` given.
    pub(super) fn body(&mut self, q: &Quant, s: &State, binds: &[(usize, Val)]) -> Res<ExprId> {
        let mut binds = binds.to_vec();
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        let ps = self.polys(&q.body, s, &binds)?;
        Some(self.conj(&ps, self.n.truth))
    }

    pub(super) fn quant(&mut self, q: &Quant, s: &State, given: Option<&Val>) -> Res<ExprId> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut out = match q.k == Quant::NONE {
            true => self.body(q, s, &binds)?,
            false => {
                let (lo, hi) = (self.bound(&q.lo, s, &binds)?, self.bound(&q.hi, s, &binds)?);
                let k = self.local(self.n.int);
                let k_val = self.atom(k, What::Word);
                let after = self.next(&k_val);
                let (from, to) = (self.le(lo.e, k), self.le(after.e, hi.e));
                let mut inner = binds.clone();
                inner.push((q.k, k_val));
                let mut body = self.body(q, s, &inner)?;
                // `any` is that not every value fails the body.
                let absurd = self.absurd();
                if q.any {
                    body = self.lg.store().pi(body, absurd);
                }
                let body = self.lg.store().pi(to, body);
                let body = self.lg.store().pi(from, body);
                let every = self.bind(true, &[k], body);
                match q.any {
                    true => self.lg.store().pi(every, absurd),
                    false => every,
                }
            }
        };
        for g in self.polys(&q.guard, s, &binds)?.into_iter().rev() {
            out = self.lg.store().pi(g, out);
        }
        Some(out)
    }

    /// `1 <= 0`.
    pub(super) fn absurd(&mut self) -> ExprId {
        let (one, zero) = (self.num(1), self.num(0));
        self.le(one.e, zero.e)
    }

    /// The claim of `ls` and `qs` at `s`.
    pub(super) fn claim(
        &mut self,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
        given: Option<&Val>,
    ) -> Res<ExprId> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut ps = self.polys(ls, s, &binds)?;
        for q in qs {
            ps.push(self.quant(q, s, given)?);
        }
        Some(self.conj(&ps, self.n.truth))
    }

    /// The claim as a function of a state.
    pub(super) fn claim_of(&mut self, ls: &[Poly], qs: &[Quant]) -> Res<ExprId> {
        let (t, s) = self.any_state();
        let p = self.claim(ls, qs, &s, None)?;
        Some(self.bind(false, &[t], p))
    }
}
