//! The walk over the statements of a body, and the proof of `wp` each needs.

use super::*;

/// A statement as the model has it: every one is one `Step`.
#[derive(Debug)]
pub(super) enum Do {
    Set(usize, Ex),
    Put(usize, Ex, Ex),
    Push(usize, Ex),
    DropLast(usize),
    /// The words and arrays hold any value.
    Forget(Vec<usize>, Vec<usize>),
    Suppose(Vec<Poly>, Vec<Quant>),
    /// The words and the elements of the arrays keep the bounds of their
    /// types, `[lo, hi)`.
    Typed(Vec<Window>, Vec<Window>),
    Check(Vec<Poly>, Ob, Option<Site>),
    Ite(Ex, Vec<Do>, Vec<Do>),
    Loop {
        /// Which loop of the body it is, from 0 in source order.
        n: usize,
        inv: Vec<Poly>,
        quants: Vec<Quant>,
        words: Vec<usize>,
        arrays: Vec<usize>,
        body: Vec<Do>,
    },
    Break,
    Continue,
    Ret(Ex),
}

/// A word or an array, and the bounds it or its elements keep.
pub(super) type Window = (usize, (i128, i128));

/// What each way of leaving a statement owes: the logic's term, and how the
/// walk proves it.
#[derive(Clone)]
pub(super) struct Posts<'a> {
    pub(super) e: ExprId,
    next: (ExprId, Next<'a>),
    broke: (ExprId, Next<'a>),
    again: (ExprId, Next<'a>),
    gave: ExprId,
}

impl<'a> Walk<'a> {
    /// That the marks of `of` hold those of `some`, and its proof.
    fn within(&mut self, some: &[usize], of: &[usize], all: &[usize]) -> Res<(ExprId, ExprId)> {
        let none = !all.iter().any(|x| some.contains(x));
        if none || all.len() == 1 && of.contains(&all[0]) {
            return Some((self.n.truth, self.n.refl));
        }
        if all.len() == 1 {
            return None;
        }
        let (l, r) = all.split_at(all.len() / 2);
        let (l, r) = (self.within(some, of, l)?, self.within(some, of, r)?);
        Some((self.both(l.0, r.0), self.pair(l.0, r.0, l.1, r.1)))
    }

    fn typed(&mut self, xs: &[Window], arrays: &[Window], s: &State) -> Res<ExprId> {
        let mut ps = Vec::new();
        for (x, (lo, hi)) in xs {
            let v = s.words[self.slot(*x)?].clone();
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            ps.push(self.le(lo.e, v.e));
            ps.push(self.le(v.e, hi.e));
        }
        for (a, (lo, hi)) in arrays {
            let a = s.arrays[self.array(*a)?];
            let k = self.local(self.n.int);
            let v = self.apps(self.n.at, &[self.seqs[a].0, k]);
            let (lo, hi) = (self.int(*lo), self.int(hi - 1));
            let (from, to) = (self.le(lo.e, v), self.le(v, hi.e));
            let p = self.both(from, to);
            ps.push(self.bind(true, &[k], p));
        }
        Some(self.conj(&ps, self.n.truth))
    }

    /// The `Step` of the statements `ds`.
    pub(super) fn steps(&mut self, ds: &[Do]) -> Res<ExprId> {
        let key = (ds.as_ptr(), ds.len());
        if let Some(e) = self.steps.get(&key).filter(|_| !ds.is_empty()) {
            return Some(*e);
        }
        let Some((d, rest)) = ds.split_first() else {
            return Some(self.model("Step.Skip", &[]));
        };
        let d = self.step(d)?;
        let rest = self.steps(rest)?;
        let e = self.model("Step.Seq", &[d, rest]);
        self.steps.insert(key, e);
        Some(e)
    }

    fn step(&mut self, d: &Do) -> Res<ExprId> {
        let edit = |w: &mut Self, a: usize, how: ExprId| {
            let a = w.array_path(a)?;
            Some(w.model("Step.Edit", &[a, how]))
        };
        Some(match d {
            Do::Set(x, e) => {
                let x = self.slot(*x)?;
                let (x, e) = (self.path(x, self.slots.len()), self.ex(e)?);
                self.model("Step.Set", &[x, e])
            }
            Do::Put(a, i, e) => {
                let (i, e) = (self.ex(i)?, self.ex(e)?);
                let how = self.model("How.Put", &[i, e]);
                edit(self, *a, how)?
            }
            Do::Push(a, e) => {
                let e = self.ex(e)?;
                let how = self.model("How.Push", &[e]);
                edit(self, *a, how)?
            }
            Do::DropLast(a) => {
                let how = self.model("How.DropLast", &[]);
                edit(self, *a, how)?
            }
            Do::Forget(xs, ars) => {
                let (xs, ars) = (self.marks(xs, self.slots), self.marks(ars, self.arrays));
                self.model("Step.Forget", &[xs, ars])
            }
            Do::Suppose(ls, qs) => {
                let c = self.claim_of(ls, qs)?;
                self.model("Step.Suppose", &[c])
            }
            Do::Typed(xs, ars) => {
                let (t, s) = self.any_state();
                let p = self.typed(xs, ars, &s)?;
                let c = self.bind(false, &[t], p);
                self.model("Step.Suppose", &[c])
            }
            Do::Check(ls, ..) => {
                let c = self.claim_of(ls, &[])?;
                self.model("Step.Check", &[c])
            }
            Do::Ite(c, a, b) => {
                let (c, a, b) = (self.ex(c)?, self.steps(a)?, self.steps(b)?);
                self.model("Step.Ite", &[c, a, b])
            }
            Do::Loop {
                n: _,
                inv,
                quants,
                words,
                arrays,
                body,
            } => {
                let (xs, ars) = (
                    self.marks(words, self.slots),
                    self.marks(arrays, self.arrays),
                );
                let (inv, body) = (self.claim_of(inv, quants)?, self.steps(body)?);
                self.model("Step.Loop", &[xs, ars, inv, body])
            }
            Do::Break => self.model("Step.Break", &[]),
            Do::Continue => self.model("Step.Continue", &[]),
            Do::Ret(e) => {
                let e = self.ex(e)?;
                self.model("Step.Ret", &[e])
            }
        })
    }

    // The walk: each function answers a proof.

    pub(super) fn posts<'b>(
        &mut self,
        next: (ExprId, Next<'b>),
        broke: (ExprId, Next<'b>),
        again: (ExprId, Next<'b>),
        gave: ExprId,
    ) -> Rc<Posts<'b>> {
        let e = self.model("Posts.mk", &[next.0, broke.0, again.0, gave]);
        Rc::new(Posts {
            e,
            next,
            broke,
            again,
            gave,
        })
    }

    /// `wp(w, step, q, at)`, unfolded once: the recursor applied, which is
    /// how the kernel spells `wp` of a statement's parts, so the two are one
    /// term and never compared by reading the rest of the program.
    fn wp(&mut self, step: ExprId, q: ExprId, at: ExprId) -> ExprId {
        if self.unread() {
            return self.n.refl;
        }
        let mut e = self.lg.value(&format!("{MODEL}.wp"));
        for x in [self.w, step, q, at] {
            let Expr::Lam(_, body) = self.lg.store().node(e) else {
                e = self.lg.store().app(e, x);
                continue;
            };
            e = self.lg.store().instantiate(body, &[x]);
        }
        e
    }

    /// Field `i` of the postconditions `q`.
    fn part(&mut self, i: u32, q: ExprId) -> ExprId {
        let posts = self.lg.store().name(&format!("{MODEL}.Posts"));
        self.lg.store().mk(Expr::Proj(posts, i, q))
    }

    /// `wp` of `ds` under `q` as a function of the state.
    fn after<'b>(&mut self, ds: &'b [Do], q: &Rc<Posts<'b>>) -> Res<(ExprId, Next<'b>)> {
        let step = self.steps(ds)?;
        let t = self.lg.store().bvar(0);
        let wp = self.wp(step, q.e, t);
        let next = self.lg.store().lam(self.n.state, wp);
        Some((next, Next::List(ds, q.clone())))
    }

    fn arrive<'b>(&mut self, next: &Next<'b>, s: &State) -> Res<ExprId> {
        match next {
            Next::List(ds, q) => self.walk(ds, s, q),
            Next::Holds(n, ls, qs) => Some(self.holds(*n, false, ls, qs, s)?.1),
            Next::Never => {
                self.ob = Ob::Never;
                let (one, zero) = (self.num(1), self.num(0));
                self.close(&one, &zero)
            }
        }
    }

    /// `owes(next, s)`.
    fn owes(&mut self, next: ExprId, s: &State) -> ExprId {
        let s = self.state(s);
        self.model("owes", &[next, s])
    }

    /// Runs `f` with the facts it adds dropped after.
    pub(super) fn scoped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let (facts, said) = (self.facts.len(), self.said.len());
        let out = f(self);
        for (_, f) in self.facts.drain(facts..) {
            if let Fact::Le(.., says) = f {
                self.order_of.remove(&says);
            }
        }
        self.quiet = self.quiet.min(facts);
        self.said.truncate(said);
        out
    }

    /// A proof of `h ==> ..`, by `f` given the local proof of `h`.
    pub(super) fn given<T: FnOnce(&mut Self, ExprId) -> Res<ExprId>>(
        &mut self,
        p: ExprId,
        f: T,
    ) -> Res<ExprId> {
        let h = self.local(p);
        let body = self.scoped(|w| f(w, h))?;
        Some(self.bind(false, &[h], body))
    }

    /// The proof that `wp` of `ds` under `q` holds at `s`.
    pub(super) fn walk<'b>(&mut self, ds: &'b [Do], s: &State, q: &Rc<Posts<'b>>) -> Res<ExprId> {
        let Some((d, rest)) = ds.split_first() else {
            return self.arrive(&q.next.1, s);
        };
        // A path costs the search nothing, and a body may have a great many.
        self.work += STEP;
        if self.work > self.most {
            return None;
        }
        let next = self.after(rest, q)?;
        match d {
            Do::Set(x, e) => {
                let v = self.value(e, s)?;
                self.names_word(&v, *x);
                let (fits, fit) = self.fits(e, s)?;
                let mut to = s.clone();
                to.words[self.slot(*x)?] = v;
                self.goes(fits, fit, &next, &to)
            }
            Do::Put(a, i, e) => {
                let (iv, v) = (self.value(i, s)?, self.value(e, s)?);
                let ((ip, ix), (ep, ex)) = (self.fits(i, s)?, self.fits(e, s)?);
                let (fits, fit) = (self.both(ip, ep), self.pair(ip, ep, ix, ex));
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = self.model("putAt", &[self.seqs[old].0, iv.e, v.e]);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Put(old, iv, v));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(fits, fit, &next, &to)
            }
            Do::Push(a, e) => {
                let v = self.value(e, s)?;
                let (fits, fit) = self.fits(e, s)?;
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = [self.n.int, self.seqs[old].0, v.e];
                let new = self.lg.app("std.logic.array-model.snoc", 1, &new);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Push(old, v));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(fits, fit, &next, &to)
            }
            Do::DropLast(a) => {
                let k = self.array(*a)?;
                let old = s.arrays[k];
                let new = self.model("dropLast", &[self.seqs[old].0]);
                let mut to = s.clone();
                to.arrays[k] = self.seq(new, Write::Pop(old));
                self.array_of.insert(to.arrays[k], *a);
                self.goes(self.n.truth, self.n.refl, &next, &to)
            }
            Do::Forget(xs, ars) => {
                let (to, locals) = self.forget(xs, ars, s)?;
                let p = self.arrive(&next.1, &to)?;
                Some(self.bind(false, &locals, p))
            }
            Do::Suppose(ls, qs) => {
                let c = self.claim(ls, qs, s, None)?;
                self.given(c, |w, h| {
                    w.reads(h, ls, qs, s, None)?;
                    w.arrive(&next.1, s)
                })
            }
            Do::Typed(xs, ars) => {
                let c = self.typed(xs, ars, s)?;
                self.given(c, |w, h| {
                    w.reads_typed(h, xs, ars, s)?;
                    w.arrive(&next.1, s)
                })
            }
            Do::Check(ls, ob, row) => {
                (self.ob, self.row) = (*ob, *row);
                let (c, shown) = self.shows(ls, &[], s, None)?;
                let owes = self.owes(next.0, s);
                let then = self.given(c, |w, h| {
                    w.reads(h, ls, &[], s, None)?;
                    w.arrive(&next.1, s)
                })?;
                let imp = self.lg.store().pi(c, owes);
                Some(self.pair(c, imp, shown, then))
            }
            Do::Ite(c, a, b) => {
                let (fits, fit) = self.fits(c, s)?;
                let v = self.value(c, s)?;
                // The record `wp` of a sequence unfolds to, field by field, so
                // the kernel compares one term with itself.
                let [broke, again, gave] = [1, 2, 3].map(|i| self.part(i, q.e));
                let (broke, again) = ((broke, q.broke.1.clone()), (again, q.again.1.clone()));
                let q = self.posts(next, broke, again, gave);
                let at = self.state(s);
                let arm = |w: &mut Self, ds: &'b [Do], yes: bool| {
                    let is = if yes { w.n.yes } else { w.n.no };
                    let holds = w.model("holding", &[v.e, is]);
                    let step = w.steps(ds)?;
                    let wp = w.wp(step, q.e, at);
                    let p = w.given(holds, |w, h| {
                        w.reads_cond(h, &v, yes);
                        // No run comes to an arm whose condition the facts
                        // rule out, so nothing past it is walked.
                        match w.never(wp) {
                            Some(p) => Some(p),
                            None => w.walk(ds, s, &q),
                        }
                    })?;
                    Some((w.lg.store().pi(holds, wp), p))
                };
                let (ap, ax) = arm(self, a, true)?;
                let (bp, bx) = arm(self, b, false)?;
                let left = self.both(fits, ap);
                let lx = self.pair(fits, ap, fit, ax);
                Some(self.pair(left, bp, lx, bx))
            }
            Do::Loop {
                n,
                inv,
                quants,
                words,
                arrays,
                body,
            } => {
                let (ip, ix) = self.holds(*n, true, inv, quants, s)?;
                let covers = self.covers(words, arrays, body)?;
                let holds = (self.claim_of(inv, quants)?, Next::Holds(*n, inv, quants));
                let step = self.steps(body)?;
                let ends = [next.0].map(|n| {
                    let [broke, again, gave] = [1, 2, 3].map(|i| self.part(i, q.e));
                    self.model("Posts.mk", &[n, broke, again, gave])
                });
                let e = self.model("turnPosts", &[holds.0, ends[0]]);
                let part = |w: &mut Self, i: u32| w.part(i, e);
                let q = Rc::new(Posts {
                    e,
                    next: (part(self, 0), holds.1.clone()),
                    broke: (part(self, 1), next.1),
                    again: (part(self, 2), holds.1),
                    gave: part(self, 3),
                });
                // `every` from the state's local on: `inv(t) ==> wp(..)`.
                let (t, any) = self.any_state();
                let claim = self.claim(inv, quants, &any, None)?;
                let wp = self.wp(step, q.e, t);
                let turn = self.lg.store().pi(claim, wp);
                let turn = self.bind(false, &[t], turn);
                let (xs, ars) = (
                    self.marks(words, self.slots),
                    self.marks(arrays, self.arrays),
                );
                let at = self.state(s);
                let every = self.model("everyState", &[xs, ars, at, turn]);
                let (to, locals) = self.forget(words, arrays, s)?;
                let c = self.claim(inv, quants, &to, None)?;
                let p = self.given(c, |w, h| {
                    w.reads(h, inv, quants, &to, None)?;
                    w.walk(body, &to, &q)
                })?;
                let p = self.bind(false, &locals, p);
                let left = self.both(ip, covers.0);
                let lx = self.pair(ip, covers.0, ix, covers.1);
                Some(self.pair(left, every, lx, p))
            }
            Do::Break => self.arrive(&q.broke.1, s),
            Do::Continue => self.arrive(&q.again.1, s),
            Do::Ret(e) => {
                let v = self.value(e, s)?;
                let (fits, fit) = self.fits(e, s)?;
                let at = self.state(s);
                let gives = self.model("gives", &[q.gave, v.e, at]);
                (self.ob, self.row) = (Ob::Check(Raises::Result), None);
                let shown = self.shows(&[], self.post, s, Some(&v))?.1;
                Some(self.pair(fits, gives, fit, shown))
            }
        }
    }

    /// The proof of `fits && owes(next, to)`.
    fn goes<'b>(
        &mut self,
        fits: ExprId,
        fit: ExprId,
        next: &(ExprId, Next<'b>),
        to: &State,
    ) -> Res<ExprId> {
        let owes = self.owes(next.0, to);
        let p = self.arrive(&next.1, to)?;
        Some(self.pair(fits, owes, fit, p))
    }

    /// `s` with a local for each word of `xs`, each array of `ars` and the
    /// clock, and those locals in the order `everyState` binds them.
    pub(super) fn forget(
        &mut self,
        xs: &[usize],
        ars: &[usize],
        s: &State,
    ) -> Res<(State, Vec<ExprId>)> {
        let mut to = s.clone();
        let mut locals = Vec::new();
        for (i, x) in self.slots.iter().enumerate() {
            if xs.contains(x) {
                let y = self.local(self.n.int);
                locals.push(y);
                to.words[i] = self.atom(y, What::Word);
                self.names_word(&to.words[i], *x);
            }
        }
        for (i, a) in self.arrays.iter().enumerate() {
            if ars.contains(a) {
                let y = self.local(self.n.list_int);
                locals.push(y);
                to.arrays[i] = self.seq(y, Write::Base);
                self.array_of.insert(to.arrays[i], *a);
            }
        }
        let nat = self.lg.k(vyrn_logic::NAT[0], 0);
        to.clock = self.local(nat);
        locals.push(to.clock);
        Some((to, locals))
    }

    /// `covers` of `ds` and its proof.
    fn covers(&mut self, xs: &[usize], ars: &[usize], ds: &[Do]) -> Res<(ExprId, ExprId)> {
        let none = (self.n.truth, self.n.refl);
        let Some((d, rest)) = ds.split_first() else {
            return Some(none);
        };
        let two = |w: &mut Self, a: (ExprId, ExprId), b: (ExprId, ExprId)| {
            (w.both(a.0, b.0), w.pair(a.0, b.0, a.1, b.1))
        };
        let d = match d {
            Do::Ite(_, a, b) => {
                let (a, b) = (self.covers(xs, ars, a)?, self.covers(xs, ars, b)?);
                two(self, a, b)
            }
            Do::Loop { body, .. } => self.covers(xs, ars, body)?,
            Do::Forget(ys, brs) => {
                let a = self.within(ys, xs, self.slots)?;
                let b = self.within(brs, ars, self.arrays)?;
                two(self, a, b)
            }
            _ => none,
        };
        let rest = self.covers(xs, ars, rest)?;
        Some(two(self, d, rest))
    }

    /// `fits` of `e` at `s` and its proof.
    fn fits(&mut self, e: &Ex, s: &State) -> Res<(ExprId, ExprId)> {
        self.ob = Ob::Fits;
        let none = (self.n.truth, self.n.refl);
        let two = |w: &mut Self, a: (ExprId, ExprId), b: (ExprId, ExprId)| {
            (w.both(a.0, b.0), w.pair(a.0, b.0, a.1, b.1))
        };
        let within = |w: &mut Self, inner: (ExprId, ExprId), v: &Val, lo: i128, hi: i128| {
            let (zero, down, hi) = (w.num(0), w.int(-lo), w.int(hi));
            let up = w.plus(v, &down);
            let (from, to) = (w.close(&zero, &up)?, w.close(v, &hi)?);
            let (fp, tp) = (w.le(zero.e, up.e), w.le(v.e, hi.e));
            let left = two(w, inner, (fp, from));
            Some(two(w, left, (tp, to)))
        };
        match e {
            Ex::Var(_) | Ex::Lit(_) | Ex::Len(_) => Some(none),
            Ex::Get(_, i) => self.fits(i, s),
            Ex::Fit(lo, m, a) => {
                let (inner, v) = (self.fits(a, s)?, self.value(a, s)?);
                within(self, inner, &v, *lo, lo + *m as i128 - 1)
            }
            Ex::Rel(_, a, b) => {
                let (a, b) = (self.fits(a, s)?, self.fits(b, s)?);
                Some(two(self, a, b))
            }
            Ex::Div(a, _) => self.fits(a, s),
            Ex::Call(..) => None,
            Ex::Op(op, args) => {
                let ps: Vec<_> = args.iter().map(|a| self.fits(a, s)).collect::<Res<_>>()?;
                let one = none;
                Some(match (*op, &ps[..]) {
                    (Calc::Add | Calc::Sub | Calc::Mul, &[a, b]) => {
                        let (inner, v) = (two(self, a, b), self.value(e, s)?);
                        within(self, inner, &v, model::INT64.0, i64::MAX as i128)?
                    }
                    (Calc::Neg, &[a]) => {
                        let (inner, v) = (two(self, one, a), self.value(e, s)?);
                        within(self, inner, &v, model::INT64.0, i64::MAX as i128)?
                    }
                    (Calc::Le, &[a, b]) => two(self, b, a),
                    (Calc::And | Calc::Or, &[a, b]) => {
                        let sum = two(self, a, b);
                        two(self, one, sum)
                    }
                    (_, &[a]) => a,
                    (_, &[a, b]) => two(self, a, b),
                    _ => return None,
                })
            }
        }
    }

    /// The claim of `ls` and `qs` at `s` and its proof.
    fn shows(
        &mut self,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
        given: Option<&Val>,
    ) -> Res<(ExprId, ExprId)> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut ps = Vec::new();
        for (i, p) in ls.iter().enumerate() {
            self.nth = i;
            ps.push(self.shows_poly(p, s, &binds)?);
        }
        for q in qs {
            let p = self.quant(q, s, given)?;
            let shown = self.shows_quant(q, s, &binds);
            ps.push((p, shown?));
        }
        Some(self.all(ps))
    }

    /// The invariant of loop `n` at `s` and its proof, where the loop starts
    /// (`entry`) or where a turn ends.
    fn holds(
        &mut self,
        n: usize,
        entry: bool,
        ls: &[Poly],
        qs: &[Quant],
        s: &State,
    ) -> Res<(ExprId, ExprId)> {
        let tags = self.tags;
        let mut ps = Vec::new();
        for (i, p) in ls.iter().enumerate() {
            let cand = tags[n].get(i).copied().flatten();
            (self.ob, self.row, self.nth) = (Ob::Inv { n, entry, cand }, None, i);
            // A candidate that failed at one arrival is dropped whatever the
            // others show.
            if cand.is_some_and(|j| self.lost.contains(&(n, j))) {
                let (l, h) = self.sides(p, s, &[])?;
                ps.push((self.le(l.e, h.e), self.n.refl));
                continue;
            }
            ps.push(self.shows_poly(p, s, &[])?);
        }
        for (i, q) in qs.iter().enumerate() {
            let cand = tags[n].get(ls.len() + i).copied().flatten();
            self.ob = Ob::Inv { n, entry, cand };
            let p = self.quant(q, s, None)?;
            let shown = match cand.is_some_and(|j| self.lost.contains(&(n, j))) {
                true => self.n.refl,
                false => {
                    self.guess = cand.is_some();
                    let shown = self.shows_quant(q, s, &[]);
                    self.guess = false;
                    shown?
                }
            };
            ps.push((p, shown));
        }
        let rest = (self.n.truth, self.n.refl);
        Some((ps.into_iter().rev()).fold(rest, |r, p| {
            (self.both(p.0, r.0), self.pair(p.0, r.0, p.1, r.1))
        }))
    }
}
