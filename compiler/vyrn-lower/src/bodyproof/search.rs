//! The search for a certificate over sums and products of facts.

use super::*;

impl<'a> Walk<'a> {
    /// `a <= b` where a fact says it, word for word or as a sum.
    pub(super) fn said_by(&mut self, a: &Val, b: &Val) -> Option<ExprId> {
        let says = b.poly.plus(&a.poly, -1);
        let (i, p, same) = (self.facts.iter().enumerate()).find_map(|(i, (p, f))| match f {
            Fact::Le(l, h, d) if **d == says => Some((i, *p, l.e == a.e && h.e == b.e)),
            _ => None,
        })?;
        match same {
            true => Some(p),
            false => self.sum(a, b, 1, &vec![(1, vec![0])], &[i], &[says]),
        }
    }

    /// `find` with one more split each time it fails.
    pub(super) fn widen<T>(
        &mut self,
        mut find: impl FnMut(&mut Self, usize) -> Option<T>,
    ) -> Option<T> {
        self.tries = TRIES;
        self.dead.clear();
        // What holds with no case split holds for the goals after this one
        // too, so the facts it finds stay.
        let first = find(self, 0);
        first.or_else(|| (1..=SPLITS).find_map(|n| self.scoped(|w| find(w, n))))
    }

    /// Whether a goal begun within the cap is past it by a quarter. Its cases,
    /// each split again, can outgrow the rest of the walk many times over, and
    /// one a little past the cap may still close.
    fn spent(&self) -> bool {
        self.work > self.most + self.most / 4
    }

    pub(super) fn search(&mut self, a: &Val, b: &Val, splits: usize) -> Res<ExprId> {
        if splits > 0 || self.supposed.is_empty() {
            return self.searched(a, b, splits);
        }
        let mut supposed = self.supposed.clone();
        supposed.sort_unstable();
        let case = (a.e, b.e, supposed);
        if self.dead.contains(&case) {
            return None;
        }
        let p = self.searched(a, b, splits);
        if p.is_none() {
            self.dead.insert(case);
        }
        p
    }

    fn searched(&mut self, a: &Val, b: &Val, splits: usize) -> Res<ExprId> {
        if self.spent() {
            return None;
        }
        if let Some(p) = self.linear(a, b) {
            return Some(p);
        }
        let open = self.saturate(a, b);
        if let Some(p) = self.linear(a, b).or_else(|| self.void(a, b)) {
            return Some(p);
        }
        if let Some(p) = self.products(a, b) {
            return Some(p);
        }
        let goal = self.le(a.e, b.e);
        if self.facts.iter().enumerate().any(|(f, (_, x))| {
            matches!(x, Fact::Every(q, ..) if q.any) && !self.said.contains(&(f, OPENED))
        }) {
            // Where `b < a`, the value an `any` claim holds of shows `1 <= 0`.
            let (one, zero, past) = (self.num(1), self.num(0), self.next(b));
            let high = self.le(past.e, a.e);
            let left = self.given(goal, |_, h| Some(h))?;
            let right = self.supposing(high, |w, h| {
                w.knows(h, &past, a);
                let (f, guards) = w.unopened()?;
                let p = w.opened(f, guards, |w| w.search(&one, &zero, splits))?;
                w.knows(p, &one, &zero);
                w.void(a, b)
            });
            if let Some(right) = right {
                return Some(self.model("ordered", &[a.e, b.e, goal, left, right]));
            }
        }
        if splits == 0 {
            return None;
        }
        // Which write an element the goal reads comes from is a case of its
        // own, and settling one ends: it counts for no split.
        if let Some((x, y)) = self.unsettled(a, b) {
            return self.split(&x, &y, goal, |w| w.search(a, b, splits));
        }
        for (x, y) in open {
            let p = self.split(&x, &y, goal, |w| w.search(a, b, splits - 1));
            if p.is_some() {
                return p;
            }
        }
        None
    }

    /// The order that settles which of the stores into its array wrote an
    /// element `a` or `b` reads, the last one first; `None` where the facts
    /// settle each, or no array has two.
    fn unsettled(&mut self, a: &Val, b: &Val) -> Option<(Val, Val)> {
        let atoms: Vec<usize> = (a.poly.ts.keys().chain(b.poly.ts.keys()).flatten())
            .copied()
            .collect();
        for i in atoms {
            let What::At(mut of, at) = self.atoms[i].1.clone() else {
                continue;
            };
            // One store is a split like any other.
            match &self.seqs[of].1 {
                Write::Put(old, ..) if matches!(self.seqs[*old].1, Write::Put(..)) => {}
                _ => continue,
            }
            while let Write::Put(old, j, _) = self.seqs[of].1.clone() {
                let (after, past) = (self.next(&at), self.next(&j));
                if self.plain(&after, &j).is_none() && self.plain(&past, &at).is_none() {
                    match (self.plain(&j, &at), self.plain(&at, &j)) {
                        (None, _) => return Some((j, at)),
                        (_, None) => return Some((at, j)),
                        _ => break,
                    }
                }
                of = old;
            }
        }
        None
    }

    /// `a <= b` from the facts and the products of two of them.
    fn products(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        if self.guess || (self.reach)(self.ob) < Reach::Bounds {
            return None;
        }
        let goal = b.poly.plus(&a.poly, -1);
        let (from, hs) = self.orders();
        let reach = Reach::Bounds;
        let (_, uses) = vcgen::scaled(&hs, &goal, reach)
            .or_else(|| vcgen::scaled(&hs, &Poly::constant(-1), reach))?;
        for (_, of) in &uses {
            let &[i, j] = &of[..] else { continue };
            let (x, Fact::Le(l, h, _)) = self.facts[from[i]].clone() else {
                continue;
            };
            let (y, Fact::Le(m, n, _)) = self.facts[from[j]].clone() else {
                continue;
            };
            let p = self.model("productOf", &[l.e, h.e, m.e, n.e, x, y]);
            let (ln, hm) = (self.times(&l, &n)?, self.times(&h, &m)?);
            let (lm, hn) = (self.times(&l, &m)?, self.times(&h, &n)?);
            let (low, high) = (self.plus(&ln, &hm), self.plus(&lm, &hn));
            self.knows(p, &low, &high);
        }
        self.linear(a, b).or_else(|| self.void(a, b))
    }

    /// The orders the facts state, each as what is at least 0, by its fact.
    fn orders(&self) -> (Vec<usize>, Vec<Poly>) {
        self.differences().map(|(i, d)| (i, d.clone())).unzip()
    }

    pub(super) fn differences(&self) -> impl Iterator<Item = (usize, &Poly)> {
        self.facts
            .iter()
            .enumerate()
            .filter_map(|(i, (_, f))| match f {
                Fact::Le(.., d) => Some((i, &**d)),
                _ => None,
            })
    }

    /// Whether the facts show `a <= b` with no split.
    pub(super) fn plain(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        self.linear(a, b)
    }

    /// Adds what the facts say of the atoms the goal reaches, and answers the
    /// orders no fact decides that would say more.
    pub(super) fn saturate(&mut self, a: &Val, b: &Val) -> Vec<(Val, Val)> {
        // Each round reads one write further back.
        const ROUNDS: usize = 64;
        let mut open = Vec::new();
        for _ in 0..ROUNDS {
            let before = self.facts.len();
            open.clear();
            let reached = self.reached(a, b);
            for i in &reached {
                self.tells(*i, &mut open);
            }
            self.implied(&mut open);
            self.apart(&mut open);
            self.alike(&reached, &mut open);
            self.far(&reached);
            self.between(&reached);
            if self.facts.len() == before || self.spent() {
                break;
            }
        }
        open
    }

    /// Orders two values that differ, where the facts order them loosely.
    fn apart(&mut self, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            let (h, Fact::Apart(a, b)) = self.facts[f].clone() else {
                continue;
            };
            if self.said.contains(&(f, OPENED)) {
                continue;
            }
            let (low, high) = (self.linear(&a, &b), self.linear(&b, &a));
            let (x, y) = match (low.is_some(), high.is_some()) {
                (true, _) => (&a, &b),
                (_, true) => (&b, &a),
                _ => {
                    open.push((a, b));
                    continue;
                }
            };
            let past = self.next(x);
            let goal = self.le(past.e, y.e);
            let side = |w: &mut Self, l: &Val, r: &Val| {
                let after = w.next(l);
                let p = w.le(after.e, r.e);
                w.given(p, |w, h| {
                    w.knows(h, &after, r);
                    w.linear(&past, y).or_else(|| w.void(&past, y))
                })
            };
            let (Some(left), Some(right)) = (side(self, &a, &b), side(self, &b, &a)) else {
                continue;
            };
            self.said.push((f, OPENED));
            let p = self.model("unequal", &[a.e, b.e, goal, h, left, right]);
            self.knows(p, &past, y);
        }
    }

    /// Adds that reads of one array at equal indexes, and one comparison of
    /// equal values, answer alike.
    fn alike(&mut self, reached: &[usize], open: &mut Vec<(Val, Val)>) {
        // Only two atoms of one kind can: a body names a great many others.
        let mut kinds: BTreeMap<(bool, usize), Vec<usize>> = BTreeMap::new();
        for &i in reached {
            let kind = match &self.atoms[i].1 {
                What::At(a, _) => (true, *a),
                What::Flag(_, Cond::Rel(k, ..)) => (false, *k),
                _ => continue,
            };
            let before = kinds.entry(kind).or_default();
            before.push(i);
            for j in before[..before.len() - 1].to_vec() {
                let told = (ATOM - 1 - i, j);
                if self.said.contains(&told) {
                    continue;
                }
                let (x, y) = (self.atoms[i].clone(), self.atoms[j].clone());
                let (v, w) = (self.atom(x.0, What::Word), self.atom(y.0, What::Word));
                let p = match (x.1, y.1) {
                    (What::At(a, s), What::At(b, t)) if a == b => {
                        let Some((l, h)) = self.equal(&s, &t, open) else {
                            continue;
                        };
                        let xs = self.seqs[a].0;
                        self.model("readSame", &[xs, s.e, t.e, l, h])
                    }
                    (What::Flag(_, Cond::Rel(k, a, b)), What::Flag(_, Cond::Rel(m, c, d)))
                        if k == m =>
                    {
                        let (Some((l, h)), Some((m, n))) =
                            (self.equal(&a, &c, open), self.equal(&b, &d, open))
                        else {
                            continue;
                        };
                        let (rel, k) = (self.relations(), self.lg.nat(k as u64));
                        self.model("relSame", &[rel, k, a.e, b.e, c.e, d.e, l, h, m, n])
                    }
                    _ => continue,
                };
                self.said.push(told);
                self.knows_same(p, &v, &w);
            }
        }
    }

    /// Adds what a quantified fact of each value and the one before it says
    /// of two reads further apart: values that rise or fall at each step do
    /// at any distance.
    fn far(&mut self, reached: &[usize]) {
        for f in 0..self.facts.len() {
            match &self.facts[f].1 {
                Fact::Every(..) if !self.said.contains(&(f, OPENED)) => {
                    if let Some((a, link)) = self.link(f) {
                        // A guard may be known only later.
                        if self.steps_of(f, a, link).is_some() {
                            self.said.push((f, OPENED));
                        }
                    }
                }
                Fact::Steps(a, ..) => {
                    let a = *a;
                    let mut reads: Vec<Val> = Vec::new();
                    for i in reached {
                        if let What::At(b, at) = &self.atoms[*i].1 {
                            // One spelling of a place is enough.
                            if *b == a && !reads.iter().any(|x| x.poly == at.poly) {
                                reads.push(at.clone());
                            }
                        }
                    }
                    for (n, x) in reads.iter().enumerate() {
                        for y in reads.iter().skip(n + 1) {
                            self.apart_by(f, x, y);
                            self.apart_by(f, y, x);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// The array fact `f` compares neighbours of, where it is a quantifier
    /// that says each value of one is at most the next, or at least.
    pub(super) fn link(&self, f: usize) -> Option<(usize, Link)> {
        let Fact::Every(q, s, _) = &self.facts[f].1 else {
            return None;
        };
        if q.any || q.k == Quant::NONE {
            return None;
        }
        // How far past `k` a term of the body reads, and the array.
        let read = |m: &Vec<usize>| {
            let [c] = m[..] else { return None };
            let Atomic::Read { a, r: 1, j } = model::atomic(c) else {
                return None;
            };
            let a = s.arrays[self.array(a)?];
            if j == q.k {
                return Some((a, 0));
            }
            let (_, at) = q.inner.iter().find(|(i, _)| *i == j)?;
            let past = at.plus(&Poly::var(q.k, 1), -1);
            past.ts.is_empty().then_some((a, past.c))
        };
        q.body.iter().find_map(|p| {
            let mut ts = p.ts.iter();
            let (x, up) = ts.next()?;
            let Some((y, down)) = ts.next() else {
                // An order's `before` of the two: false the later one first,
                // or true the earlier one first.
                let [c] = x[..] else { return None };
                let (k, x, y) = model::rel_parts(c)?;
                let ((a, i), (b, j)) = (read(&vec![x])?, read(&vec![y])?);
                let (later, says) = match i > j {
                    true => (i, *up == -1 && p.c <= 0),
                    false => (j, *up == 1 && p.c <= -1),
                };
                let pair = a == b && (i - j).abs() == 1 && self.typing_of.o.contains(&k);
                let link = Link {
                    way: Way::Level(k),
                    high: later,
                    whole: i > j && p.c == 0 && q.body.len() == 1,
                };
                return (pair && says).then_some((a, link));
            };
            let ((a, i), (b, j)) = (read(x)?, read(y)?);
            let (high, low, sign) = if i > j { (i, j, *up) } else { (j, i, *down) };
            let pair = ts.next().is_none() && a == b && high == low + 1;
            let says = p.c <= 0 && *up == -*down && sign.abs() == 1;
            let way = if sign == 1 { Way::Rises } else { Way::Falls };
            let whole = p.c == 0 && q.body.len() == 1;
            (pair && says).then_some((a, Link { way, high, whole }))
        })
    }

    /// Adds that array `a` rises or falls at each step, as fact `f` says of
    /// its neighbours.
    fn steps_of(&mut self, f: usize, a: usize, link: Link) -> Res<()> {
        let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
            return None;
        };
        let binds: Vec<(usize, Val)> = given.iter().map(|v| (self.r, v.clone())).collect();
        self.guards(&q, &s, &binds, &mut Vec::new())?;
        let high = self.int(link.high);
        let (lo, hi) = (
            self.bound(&q.lo, &s, &binds)?,
            self.bound(&q.hi, &s, &binds)?,
        );
        let (lo, hi) = (self.plus(&lo, &high), self.plus(&hi, &high));
        let k = self.local(self.n.int);
        let k_val = self.atom(k, What::Word);
        let past = self.next(&k_val);
        let (above, below) = (self.le(lo.e, k), self.le(past.e, hi.e));
        let (above, below) = (self.local(above), self.local(below));
        let step = self.scoped(|w| {
            w.knows(above, &lo, &k_val);
            w.knows(below, &past, &hi);
            let one = w.num(1);
            let (at, before) = (w.minus(&k_val, &high), w.minus(&k_val, &one));
            w.instance(h, &q, &s, given.as_ref(), &at, &mut Vec::new())?;
            // The fact spells each place its own way.
            let (low, top) = (w.read_as(a, &before)?, w.read_as(a, &k_val)?);
            match link.way {
                Way::Rises => w.linear(&low, &top),
                Way::Falls => w.linear(&top, &low),
                Way::Level(k) => {
                    let first = w.related(k, &low, &top);
                    w.lawful(k, &low, &top, &first);
                    let (back, zero) = (w.related(k, &top, &low), w.num(0));
                    // Each spelling of a place compares as the others do.
                    let reached = w.reached(&back, &zero);
                    w.alike(&reached, &mut Vec::new());
                    w.linear(&back, &zero)
                }
            }
        })?;
        let step = self.bind(false, &[k, above, below], step);
        self.facts.push((step, Fact::Steps(a, link.way, lo, hi)));
        Some(())
    }
}
