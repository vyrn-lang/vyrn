//! Goals, the certificates that close them and what is said of one nothing closes.

use super::*;

impl<'a> Walk<'a> {
    /// The atom `i` in Vyrn.
    pub(super) fn spelled(&self, i: usize) -> String {
        let array = |a: &usize| self.array_of.get(a).copied();
        let of = |v: &Val| self.sum_of(&v.poly);
        let said = |part: Option<Part>| {
            (part.and_then(|part| (self.say)(part))).unwrap_or_else(|| ANY.into())
        };
        if let Some(name) = self.apart.get(&i) {
            return name.clone();
        }
        self.spells.borrow_mut().insert(i);
        match &self.atoms[i].1 {
            What::Word => said(self.word_of.get(&i).map(|x| Part::Word(*x))),
            What::Count(a) => said(array(a).map(Part::Count)),
            What::At(a, at) => said(array(a).map(|a| Part::At(a, self.sum_of(&at.poly)))),
            What::Quotient(v, d) => match of(v) {
                v if v.contains(' ') => format!("(({v}) / {d})"),
                v => format!("({v} / {d})"),
            },
            What::Flag(_, Cond::Less(a, b)) => format!("({} < {})", of(a), of(b)),
            What::Flag(_, Cond::Same(a, b)) => format!("({} == {})", of(a), of(b)),
            What::Flag(_, Cond::Not(a)) => format!("!({})", of(a)),
            What::Flag(_, Cond::Rel(k, a, b)) => format!("rel{k}({}, {})", of(a), of(b)),
        }
    }

    pub(super) fn all(&mut self, ps: Vec<(ExprId, ExprId)>) -> (ExprId, ExprId) {
        (ps.into_iter().rev()).fold((self.n.truth, self.n.refl), |r, p| {
            (self.both(p.0, r.0), self.pair(p.0, r.0, p.1, r.1))
        })
    }

    pub(super) fn shows_poly(
        &mut self,
        p: &Poly,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<(ExprId, ExprId)> {
        let (l, h) = self.sides(p, s, binds)?;
        Some((self.le(l.e, h.e), self.close(&l, &h)?))
    }

    pub(super) fn shows_quant(
        &mut self,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<ExprId> {
        self.scoped(|w| {
            let mut locals = Vec::new();
            for g in &q.guard {
                let (l, h) = w.sides(g, s, binds)?;
                let p = w.le(l.e, h.e);
                let x = w.local(p);
                w.knows(x, &l, &h);
                locals.push(x);
            }
            if q.any {
                if w.names() {
                    return Some(w.n.refl);
                }
                let given = w.facts.len();
                let (_, _, every) = w.fails(q, s, binds)?;
                let h = w.local(every);
                locals.push(h);
                let Some(p) = w.widen(|w, n| w.witness(h, q, s, binds, n)) else {
                    return w.misses(given, None, |w| w.claimed(q, s, binds));
                };
                return Some(w.bind(false, &locals, p));
            }
            let mut binds = binds.to_vec();
            if q.k != Quant::NONE {
                let (lo, hi) = (w.bound(&q.lo, s, &binds)?, w.bound(&q.hi, s, &binds)?);
                let k = w.local(w.n.int);
                let k_val = w.atom(k, What::Word);
                w.names_word(&k_val, q.k);
                let after = w.next(&k_val);
                let (from, to) = (w.le(lo.e, k), w.le(after.e, hi.e));
                let (a, b) = (w.local(from), w.local(to));
                w.knows(a, &lo, &k_val);
                w.knows(b, &after, &hi);
                locals.extend([k, a, b]);
                binds.push((q.k, k_val));
            }
            for (j, lo) in &q.inner {
                let v = w.bound(lo, s, &binds)?;
                binds.push((*j, v));
            }
            let mut ps = Vec::new();
            for p in &q.body {
                ps.push(w.shows_poly(p, s, &binds)?);
            }
            let p = w.all(ps).1;
            Some(w.bind(false, &locals, p))
        })
    }

    /// The local `k`, `q`'s body at it, and that each `k` in range fails it.
    fn fails(
        &mut self,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<(Val, ExprId, ExprId)> {
        let (lo, hi) = (self.bound(&q.lo, s, binds)?, self.bound(&q.hi, s, binds)?);
        let k = self.local(self.n.int);
        let k_val = self.atom(k, What::Word);
        let after = self.next(&k_val);
        let (from, to) = (self.le(lo.e, k), self.le(after.e, hi.e));
        let mut inner = binds.to_vec();
        inner.push((q.k, k_val.clone()));
        let body = self.body(q, s, &inner)?;
        let absurd = self.absurd();
        let out = self.lg.store().pi(body, absurd);
        let out = self.lg.store().pi(to, out);
        let out = self.lg.store().pi(from, out);
        let every = self.bind(true, &[k], out);
        Some((k_val, body, every))
    }

    /// The proof of `1 <= 0` from `h`, that each value fails `q`'s body, by
    /// one that does not.
    fn witness(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        splits: usize,
    ) -> Res<ExprId> {
        let (one, zero) = (self.num(1), self.num(0));
        let open = self.saturate(&one, &zero);
        if let Some(p) = self.void(&one, &zero) {
            return Some(p);
        }
        if let Some((f, i)) = self.unopened() {
            return self.opened(f, i, |w| w.witness(h, q, s, binds, splits));
        }
        let mut tries: Vec<Val> = Vec::new();
        for i in (0..self.atoms.len()).rev() {
            let at = match &self.atoms[i].1 {
                What::At(_, at) => at.clone(),
                _ => continue,
            };
            if !tries.iter().any(|v| v.poly == at.poly) {
                tries.push(at);
            }
        }
        tries.push(self.bound(&q.lo, s, binds)?);
        for k in tries {
            let p = self.scoped(|w| w.shown_at(h, q, s, binds, &k));
            if p.is_some() {
                return p;
            }
        }
        if splits == 0 {
            return None;
        }
        let absurd = self.absurd();
        for (x, y) in open {
            let p = self.split(&x, &y, absurd, |w| w.witness(h, q, s, binds, splits - 1));
            if p.is_some() {
                return p;
            }
        }
        None
    }

    /// `h` at `k`, where the facts show `k` in range and the body of it.
    fn shown_at(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        k: &Val,
    ) -> Res<ExprId> {
        let (lo, hi) = (self.bound(&q.lo, s, binds)?, self.bound(&q.hi, s, binds)?);
        let after = self.next(k);
        let from = self.linear(&lo, k)?;
        let to = self.linear(&after, &hi)?;
        let mut binds = binds.to_vec();
        binds.push((q.k, k.clone()));
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        let mut ps = Vec::new();
        for p in &q.body {
            let (l, r) = self.sides(p, s, &binds)?;
            let shown = self.scoped(|w| w.search(&l, &r, 1))?;
            ps.push((self.le(l.e, r.e), shown));
        }
        let body = self.all(ps).1;
        Some(self.apps(h, &[k.e, from, to, body]))
    }

    /// A known `any` claim no value is taken from yet, its guards shown.
    pub(super) fn unopened(&mut self) -> Option<(usize, Vec<ExprId>)> {
        for f in 0..self.facts.len() {
            if self.said.contains(&(f, OPENED)) {
                continue;
            }
            let Fact::Every(q, s, given) = self.facts[f].1.clone() else {
                continue;
            };
            if !q.any {
                continue;
            }
            let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
            let guards: Option<Vec<ExprId>> = (q.guard.iter())
                .map(|g| {
                    let (l, r) = self.sides(g, &s, &binds)?;
                    self.linear(&l, &r)
                })
                .collect();
            if let Some(gs) = guards {
                return Some((f, gs));
            }
        }
        None
    }

    /// The proof of `1 <= 0` by `then`, which reads a value the `any` claim
    /// of fact `f` holds of.
    pub(super) fn opened(
        &mut self,
        f: usize,
        guards: Vec<ExprId>,
        then: impl FnOnce(&mut Self) -> Res<ExprId>,
    ) -> Res<ExprId> {
        let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
            return None;
        };
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
        let (lo, hi) = (
            self.bound(&q.lo, &s, &binds)?,
            self.bound(&q.hi, &s, &binds)?,
        );
        let (k, body, _) = self.fails(&q, &s, &binds)?;
        let after = self.next(&k);
        let (from, to) = (self.le(lo.e, k.e), self.le(after.e, hi.e));
        let (a, b, c) = (self.local(from), self.local(to), self.local(body));
        let p = self.scoped(|w| {
            w.said.push((f, OPENED));
            w.knows(a, &lo, &k);
            w.knows(b, &after, &hi);
            let mut binds = binds.clone();
            binds.push((q.k, k.clone()));
            w.reads_body(c, &q, &s, &binds)?;
            then(w)
        })?;
        let p = self.bind(false, &[k.e, a, b, c], p);
        let args = [&guards[..], &[p]].concat();
        Some(self.apps(h, &args))
    }

    /// [`Walk::given`], in a case of the search.
    pub(super) fn supposing(
        &mut self,
        p: ExprId,
        f: impl FnOnce(&mut Self, ExprId) -> Res<ExprId>,
    ) -> Res<ExprId> {
        self.supposed.push(p);
        let out = self.given(p, f);
        self.supposed.pop();
        out
    }

    /// The proof of `goal` by `then` where `x <= y` and where `y < x`.
    pub(super) fn split(
        &mut self,
        x: &Val,
        y: &Val,
        goal: ExprId,
        mut then: impl FnMut(&mut Self) -> Res<ExprId>,
    ) -> Res<ExprId> {
        self.tries = self.tries.checked_sub(1)?;
        let past = self.next(y);
        let (low, high) = (self.le(x.e, y.e), self.le(past.e, x.e));
        let left = self.supposing(low, |w, h| {
            w.knows(h, x, y);
            then(w)
        })?;
        let right = self.supposing(high, |w, h| {
            w.knows(h, &past, x);
            then(w)
        })?;
        Some(self.model("ordered", &[x.e, y.e, goal, left, right]))
    }

    /// Adds what `h`, a proof of the claim of `ls` and `qs` at `s`, states.
    pub(super) fn reads(
        &mut self,
        mut h: ExprId,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
        given: Option<&Val>,
    ) -> Res<()> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        for p in ls {
            let (l, hi) = self.sides(p, s, &binds)?;
            let x = self.side(0, h);
            self.knows(x, &l, &hi);
            h = self.side(1, h);
        }
        for q in qs {
            let x = self.side(0, h);
            match q.k == Quant::NONE && q.guard.is_empty() {
                true => self.reads_body(x, q, s, &binds)?,
                false => {
                    // One claim of one state says nothing twice.
                    let same = |f: &(ExprId, Fact)| match &f.1 {
                        Fact::Every(p, t, v) => {
                            **p == *q && t.same(s) && v.as_ref().map(|v| v.e) == given.map(|v| v.e)
                        }
                        _ => false,
                    };
                    if !self.facts.iter().any(same) {
                        let every =
                            Fact::Every(Rc::new(q.clone()), Rc::new(s.clone()), given.cloned());
                        self.facts.push((x, every));
                    }
                }
            }
            h = self.side(1, h);
        }
        Some(())
    }

    /// Adds what `h`, a proof of `q`'s body, states.
    pub(super) fn reads_body(
        &mut self,
        mut h: ExprId,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
    ) -> Res<()> {
        let mut binds = binds.to_vec();
        for (j, lo) in &q.inner {
            let v = self.bound(lo, s, &binds)?;
            binds.push((*j, v));
        }
        for p in &q.body {
            let (l, hi) = self.sides(p, s, &binds)?;
            let x = self.side(0, h);
            self.knows(x, &l, &hi);
            h = self.side(1, h);
        }
        Some(())
    }

    pub(super) fn reads_typed(
        &mut self,
        mut h: ExprId,
        xs: &[Window],
        ars: &[Window],
        s: &State,
    ) -> Res<()> {
        for (x, (lo, hi)) in xs {
            let v = s.words[self.slot(*x)?].clone();
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            for (l, r) in [(&lo, &v), (&v, &hi)] {
                let x = self.side(0, h);
                self.typing.insert(x);
                self.knows(x, l, r);
                h = self.side(1, h);
            }
        }
        for (a, w) in ars {
            let x = self.side(0, h);
            let a = s.arrays[self.array(*a)?];
            self.facts.push((x, Fact::Elems(a, *w)));
            h = self.side(1, h);
        }
        Some(())
    }

    /// Adds what `h`, a proof that `v` read as a condition is `yes`, states.
    pub(super) fn reads_cond(&mut self, h: ExprId, v: &Val, yes: bool) {
        let zero = self.num(0);
        let what = match *v.shape {
            Shape::Atom(i) => self.atoms[i].1.clone(),
            _ => What::Word,
        };
        match (what, yes) {
            (What::Flag(_, Cond::Less(a, b)), true) => {
                let p = self.model("flagBefore", &[a.e, b.e, h]);
                let a = self.next(&a);
                self.knows(p, &a, &b);
            }
            (What::Flag(_, Cond::Less(a, b)), false) => {
                let p = self.model("flagNotBefore", &[a.e, b.e, h]);
                self.knows(p, &b, &a);
            }
            (What::Flag(_, Cond::Same(a, b)), true) => {
                let p = self.model("flagSame", &[a.e, b.e, h]);
                self.knows_same(p, &a, &b);
            }
            (What::Flag(_, Cond::Same(a, b)), false) => {
                let p = self.model("flagApart", &[a.e, b.e, h]);
                self.facts.push((p, Fact::Apart(a, b)));
            }
            (What::Flag(_, Cond::Not(a)), _) => {
                let name = if yes { "turnedYes" } else { "turnedNo" };
                let p = self.model(name, &[a.e, h]);
                self.reads_cond(p, &a, !yes);
            }
            (What::Flag(p, Cond::Rel(..)), true) => {
                let one = self.num(1);
                let p = self.model("flagYes", &[p, h]);
                self.knows(p, &one, v);
            }
            (What::Flag(p, Cond::Rel(..)), false) => {
                let p = self.model("flagNo", &[p, h]);
                self.knows(p, v, &zero);
            }
            (_, true) => {
                let p = self.model("wordYes", &[v.e, h]);
                self.facts.push((p, Fact::Apart(v.clone(), zero)));
            }
            (_, false) => {
                let p = self.model("wordNo", &[v.e, h]);
                self.knows_same(p, v, &zero);
            }
        }
        // The branch on a comparison says its value too.
        if let Shape::Atom(i) = *v.shape {
            if let What::Flag(p, c) = &self.atoms[i].1 {
                if !matches!(c, Cond::Rel(..)) {
                    self.said.push((ATOM - 1 - i, i));
                    let (p, one) = (*p, self.num(1));
                    let zero = self.num(0);
                    match yes {
                        true => {
                            let p = self.model("flagYes", &[p, h]);
                            self.knows(p, &one, v);
                        }
                        false => {
                            let p = self.model("flagNo", &[p, h]);
                            self.knows(p, v, &zero);
                        }
                    }
                }
            }
        }
    }

    // The leaves: `a <= b` from the facts.

    /// The proof of `a <= b`, or a refusal it records.
    pub(super) fn close(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        // A round that dropped a candidate proves nothing: only the other
        // candidates' goals still tell it something, and a row's goal, as what
        // the candidates do not show together, fewer do not.
        let cand = matches!(self.ob, Ob::Inv { cand: Some(_), .. });
        if !self.lost.is_empty() && !cand && !self.every || self.named() || self.names() {
            return Some(self.n.refl);
        }
        // What a fact says needs no search and counts against no cap: a loop
        // keeps most of its invariant by writing nothing it reads.
        if let Some(p) = self.said_by(a, b) {
            return Some(p);
        }
        if self.work > self.most {
            return None;
        }
        let given = self.facts.len();
        let p = self.widen(|w, n| w.search(a, b, n));
        p.or_else(|| {
            let goal = b.poly.plus(&a.poly, -1);
            self.misses(given, Some(&goal), |w| w.order(&goal))
        })
    }
}
