//! What laws of arrays give: equal arrays, instances of a quantifier, reads in range.

use super::*;

impl<'a> Walk<'a> {
    /// Adds how the reads at `x` and at a later `y` compare, by the steps
    /// fact `f` states.
    pub(super) fn apart_by(&mut self, f: usize, x: &Val, y: &Val) -> Res<()> {
        let (step, Fact::Steps(a, way, lo, hi)) = self.facts[f].clone() else {
            return None;
        };
        let later = self.linear(x, y)?;
        let (from, to) = (self.read(a, x), self.read(a, y));
        let (l, r) = match way {
            Way::Rises => (from, to),
            Way::Falls => (to, from),
            Way::Level(k) => (self.related(k, &to, &from), self.num(0)),
        };
        if self.linear(&l, &r).is_some() {
            return None;
        }
        let (after, end) = (self.next(x), self.next(y));
        let (start, end) = (self.linear(&lo, &after)?, self.linear(&end, &hi)?);
        let xs = self.seqs[a].0;
        let given = [xs, lo.e, hi.e, x.e, y.e, step, start, later, end];
        let p = match way {
            Way::Rises => self.model("risesFar", &given),
            Way::Falls => self.model("fallsFar", &given),
            Way::Level(k) => {
                let (level, one_way) = (self.law(Law::Level(k))?, self.law(Law::OneWay(k))?);
                let (rel, k) = (self.relations(), self.lg.nat(k as u64));
                let (at, says) = given.split_at(5);
                let args = [&[rel, k][..], at, &[level, one_way], says].concat();
                self.model("levelFar", &args)
            }
        };
        self.knows(p, &l, &r);
        Some(())
    }

    /// The proof of a law of the body's relations.
    fn law(&self, of: Law) -> Res<ExprId> {
        self.laws.iter().find(|(l, _)| *l == of).map(|(_, h)| *h)
    }

    /// Adds, of each three values an order compares pairwise, that it puts
    /// the outer two in order only by the one between.
    pub(super) fn between(&mut self, reached: &[usize]) {
        let mut pairs: QuickMap<(usize, ExprId, ExprId), usize> = QuickMap::default();
        for i in reached {
            if let What::Flag(_, Cond::Rel(k, a, b)) = &self.atoms[*i].1 {
                if self.typing_of.o.contains(k) {
                    pairs.insert((*k, a.e, b.e), *i);
                }
            }
        }
        let mut found = Vec::new();
        for ((k, z, x), i) in &pairs {
            for ((m, w, y), j) in &pairs {
                if k == m && z == w && x != y && z != y && z != x {
                    if let Some(n) = pairs.get(&(*k, *y, *x)) {
                        found.push((*k, *i, *j, *n));
                    }
                }
            }
        }
        found.sort_unstable();
        for (k, i, j, n) in found {
            let told = (BETWEEN - i, j);
            if self.said.contains(&told) {
                continue;
            }
            let Some(level) = self.law(Law::Level(k)) else {
                continue;
            };
            self.said.push(told);
            let flag = |w: &Self, i: usize| match &w.atoms[i].1 {
                What::Flag(_, Cond::Rel(_, a, b)) => Some((a.clone(), b.clone())),
                _ => None,
            };
            let (Some((z, x)), Some((y, _))) = (flag(self, i), flag(self, n)) else {
                continue;
            };
            let (outer, first, second) = (
                self.related(k, &z, &x),
                self.related(k, &z, &y),
                self.related(k, &y, &x),
            );
            let (rel, r) = (self.relations(), self.lg.nat(k as u64));
            let p = self.model("levelHolds", &[rel, r, x.e, y.e, z.e, level]);
            let both = self.plus(&first, &second);
            self.knows(p, &outer, &both);
        }
    }

    /// The read of array `a` at `at`, which each read a fact has at an equal
    /// place is known to be.
    pub(super) fn read_as(&mut self, a: usize, at: &Val) -> Res<Val> {
        let out = self.read(a, at);
        for i in 0..self.atoms.len() {
            let v = match &self.atoms[i].1 {
                What::At(b, v) if *b == a && v.poly == at.poly && v.e != at.e => v.clone(),
                _ => continue,
            };
            let (up, down) = (self.linear(at, &v)?, self.linear(&v, at)?);
            let p = self.model("readSame", &[self.seqs[a].0, at.e, v.e, up, down]);
            let same = self.read(a, &v);
            self.knows_same(p, &out, &same);
        }
        Some(out)
    }

    /// The proofs of `a <= b` and `b <= a`, open where only one holds.
    pub(super) fn equal(
        &mut self,
        a: &Val,
        b: &Val,
        open: &mut Vec<(Val, Val)>,
    ) -> Option<(ExprId, ExprId)> {
        match (self.linear(a, b), self.linear(b, a)) {
            (Some(l), Some(h)) => Some((l, h)),
            (Some(_), None) => {
                self.asked(b, a, open);
                None
            }
            (None, Some(_)) => {
                self.asked(a, b, open);
                None
            }
            _ => None,
        }
    }

    /// Adds the body of each fact that binds nothing and whose guard holds.
    pub(super) fn implied(&mut self, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            let (h, Fact::Every(q, s, given)) = self.facts[f].clone() else {
                continue;
            };
            if q.k != Quant::NONE || self.said.contains(&(f, OPENED)) {
                continue;
            }
            let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v)).into_iter().collect();
            if let Some(args) = self.guards(&q, &s, &binds, open) {
                self.said.push((f, OPENED));
                let p = self.apps(h, &args);
                let _ = self.reads_body(p, &q, &s, &binds);
            }
        }
    }

    /// The proofs of `q`'s guards, or the first one open.
    pub(super) fn guards(
        &mut self,
        q: &Quant,
        s: &State,
        binds: &[(usize, Val)],
        open: &mut Vec<(Val, Val)>,
    ) -> Option<Vec<ExprId>> {
        let mut out = Vec::new();
        for g in &q.guard {
            let (l, r) = self.sides(g, s, binds)?;
            out.push(self.asked(&l, &r, open)?);
        }
        Some(out)
    }

    /// `a <= b` from the facts, which is open where they do not refute it.
    fn asked(&mut self, a: &Val, b: &Val, open: &mut Vec<(Val, Val)>) -> Res<ExprId> {
        let p = self.linear(a, b);
        if p.is_none()
            && !open
                .iter()
                .any(|(x, y)| x.poly == a.poly && y.poly == b.poly)
        {
            let past = self.next(b);
            if self.linear(&past, a).is_none() {
                open.push((a.clone(), b.clone()));
            }
        }
        p
    }

    /// The atoms of the goal and of each fact that shares one with those.
    pub(super) fn reached(&self, a: &Val, b: &Val) -> Vec<usize> {
        fn atoms(v: &Val) -> impl Iterator<Item = usize> + '_ {
            v.poly.ts.keys().flatten().copied()
        }
        let mut seen = Seen::default();
        atoms(a).chain(atoms(b)).for_each(|x| seen.add(x));
        let all = seen.met.is_empty();
        let goal: Vec<usize> = (seen.met.iter())
            .filter_map(|i| match &self.atoms[*i].1 {
                What::At(a, _) => Some(*a),
                _ => None,
            })
            .collect();
        let pairs: Vec<(&Val, &Val)> = (self.facts.iter())
            .filter_map(|(_, f)| match f {
                Fact::Le(l, h, _) | Fact::Apart(l, h) => Some((l, h)),
                _ => None,
            })
            .collect();
        // A fact not known to agree with the others may show that no run
        // comes here, whatever the goal is.
        for (_, f) in self.facts.iter().skip(self.quiet) {
            if let Fact::Le(l, h, _) | Fact::Apart(l, h) = f {
                atoms(l).chain(atoms(h)).for_each(|x| seen.add(x));
            }
        }
        // A comparison may answer as one of equal values does, and a read
        // the goal makes as one of its array at an equal index.
        let like = |i: usize| match &self.atoms[i].1 {
            What::Flag(_, Cond::Rel(k, ..)) => Some((true, *k)),
            What::At(a, _) if goal.contains(a) => Some((false, *a)),
            _ => None,
        };
        let mut left = pairs.clone();
        let mut kinds: QuickSet<(bool, usize)> = QuickSet::default();
        // Of `seen`, in the order met, those whose parts are followed.
        let mut followed = 0;
        loop {
            let before = seen.met.len();
            left.retain(|(l, h)| {
                let own = || atoms(l).chain(atoms(h));
                let shares = all || own().any(|x| seen.has(x));
                if shares {
                    own().for_each(|x| seen.add(x));
                }
                !shares
            });
            // The values an atom compares and the index it reads at.
            let mut more = false;
            while followed < seen.met.len() {
                let i = seen.met[followed];
                followed += 1;
                match &self.atoms[i].1 {
                    What::At(_, v) | What::Quotient(v, _) => atoms(v).for_each(|x| seen.add(x)),
                    What::Flag(_, Cond::Rel(_, x, y)) => {
                        atoms(x).chain(atoms(y)).for_each(|x| seen.add(x));
                    }
                    _ => {}
                }
                if let Some(k) = like(i) {
                    more |= kinds.insert(k);
                }
            }
            if more {
                for (l, h) in &pairs {
                    for i in atoms(l).chain(atoms(h)) {
                        if like(i).is_some_and(|k| kinds.contains(&k)) {
                            seen.add(i);
                        }
                    }
                }
            }
            if seen.met.len() == before && followed == before {
                seen.met.sort_unstable();
                return seen.met;
            }
        }
    }

    /// Adds what is known of atom `i`.
    pub(super) fn tells(&mut self, i: usize, open: &mut Vec<(Val, Val)>) {
        let (e, what) = self.atoms[i].clone();
        let v = self.atom(e, What::Word);
        let once = (ATOM, i);
        let told = self.said.contains(&once);
        match what {
            What::Word => {}
            What::Flag(p, c) if !told => {
                self.said.push(once);
                let (zero, one) = (self.num(0), self.num(1));
                let (l, h) = (self.model("flagLow", &[p]), self.model("flagHigh", &[p]));
                self.knows(l, &zero, &v);
                self.knows(h, &v, &one);
                if let Cond::Rel(k, a, b) = c {
                    self.lawful(k, &a, &b, &v);
                }
            }
            // A comparison says what it compares once its value is known.
            What::Flag(_, Cond::Rel(..)) => {}
            What::Flag(p, _) => {
                let known = (ATOM - 1 - i, i);
                if self.said.contains(&known) {
                    return;
                }
                let (zero, one) = (self.num(0), self.num(1));
                let (yes, h) = if let Some(h) = self.linear(&one, &v) {
                    (true, self.model("flagOn", &[p, h]))
                } else if let Some(h) = self.linear(&v, &zero) {
                    (false, self.model("flagOff", &[p, h]))
                } else {
                    return;
                };
                self.reads_cond(h, &v, yes);
            }
            What::Quotient(n, d) if !told => {
                let (zero, by) = (self.num(0), self.num(u128::from(d)));
                let less = self.lg.nat(d - 1);
                let past = self.next(&n);
                let Some(most) = self.times(&by, &v) else {
                    return;
                };
                if let Some(h) = self.plain(&zero, &n) {
                    let p = self.model("quotientUp", &[n.e, less, h]);
                    let (low, high) = (self.side(0, p), self.side(1, p));
                    let next = self.plus(&most, &by);
                    self.knows(low, &most, &n);
                    self.knows(high, &past, &next);
                } else if let Some(h) = self.plain(&past, &zero) {
                    let p = self.model("quotientDown", &[n.e, less, h]);
                    let (low, high) = (self.side(0, p), self.side(1, p));
                    let (next, up) = (self.next(&most), self.plus(&n, &by));
                    self.knows(low, &n, &most);
                    self.knows(high, &next, &up);
                } else {
                    open.push((zero, n));
                    return;
                }
                self.said.push(once);
            }
            What::Quotient(..) => {}
            What::Count(a) if !told => {
                let xs = self.seqs[a].0;
                let zero = self.num(0);
                let floor = self.model("countFloor", &[xs]);
                match self.seqs[a].1.clone() {
                    Write::Base => {}
                    Write::Put(old, i, x) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let p = self.model("putCount", &[ys, i.e, x.e]);
                        self.knows_same(p, &v, &n);
                    }
                    Write::Push(old, x) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let p = self.model("pushCount", &[ys, x.e]);
                        let n = self.next(&n);
                        self.knows_same(p, &v, &n);
                    }
                    Write::Pop(old) => {
                        let (ys, n) = (self.seqs[old].0, self.count(old));
                        let one = self.num(1);
                        if let Some(h) = self.plain(&one, &n) {
                            let p = self.model("popCount", &[ys, h]);
                            let less = self.next(&v);
                            self.knows_same(p, &less, &n);
                        } else if let Some(h) = self.plain(&n, &zero) {
                            let p = self.model("popNone", &[ys, h]);
                            self.knows(p, &v, &zero);
                        } else {
                            open.push((n, zero));
                            return;
                        }
                    }
                }
                self.said.push(once);
                self.knows(floor, &zero, &v);
            }
            What::Count(_) => {}
            What::At(a, at) => {
                if !told && !self.tells_read(a, &at, &v, open) {
                    return;
                }
                if !told {
                    self.said.push(once);
                }
                self.instances(a, i, &at, open);
            }
        }
    }

    /// Adds what the laws of relation `k` say of `v`, whether it holds of `a`
    /// and `b`.
    pub(super) fn lawful(&mut self, k: usize, a: &Val, b: &Val, v: &Val) {
        for (law, h) in self.laws.clone() {
            let rel = self.relations();
            match law {
                Law::OneWay(o) if o == k => {
                    let back = self.related(k, b, a);
                    let k = self.lg.nat(k as u64);
                    let p = self.model("oneWayHolds", &[rel, k, a.e, b.e, h]);
                    let one = self.num(1);
                    let both = self.plus(v, &back);
                    self.knows(p, &both, &one);
                }
                Law::InTurn(t, x, y) if t == k => {
                    let first = self.related(x, a, b);
                    let [t, x, y] = [t, x, y].map(|k| self.lg.nat(k as u64));
                    let p = self.model("inTurnHolds", &[rel, t, x, y, a.e, b.e, h]);
                    self.knows(p, &first, v);
                }
                Law::Turned(t, x) if t == k => {
                    let back = self.related(x, b, a);
                    let [t, x] = [t, x].map(|k| self.lg.nat(k as u64));
                    let p = self.model("reverseHolds", &[rel, t, x, a.e, b.e, h]);
                    self.knows_same(p, v, &back);
                }
                _ => {}
            }
        }
    }

    /// Adds what the write that made array `a` says of its element `v` at
    /// `at`; false where which element it is stays open.
    fn tells_read(&mut self, a: usize, at: &Val, v: &Val, open: &mut Vec<(Val, Val)>) -> bool {
        match self.seqs[a].1.clone() {
            Write::Base => true,
            Write::Put(old, j, x) => {
                let ys = self.seqs[old].0;
                let past = self.next(at);
                if let Some(h) = self.plain(&past, &j) {
                    let was = self.read(old, at);
                    let p = self.model("putBefore", &[ys, j.e, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                let past = self.next(&j);
                if let Some(h) = self.plain(&past, at) {
                    let was = self.read(old, at);
                    let p = self.model("putPast", &[ys, j.e, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                let (up, down) = (self.plain(&j, at), self.plain(at, &j));
                let (zero, n) = (self.num(0), self.count(old));
                let next = self.next(&j);
                let floor = self.plain(&zero, &j);
                let room = self.plain(&next, &n);
                match (up, down) {
                    (Some(up), Some(down)) => {
                        if let (Some(floor), Some(room)) = (floor, room) {
                            let args = [ys, j.e, x.e, at.e, floor, room, up, down];
                            let p = self.model("putOn", &args);
                            self.knows_same(p, v, &x);
                            return true;
                        }
                    }
                    (None, _) => open.push((j, at.clone())),
                    (_, None) => open.push((at.clone(), j)),
                }
                false
            }
            Write::Push(old, x) => {
                let (ys, n) = (self.seqs[old].0, self.count(old));
                let past = self.next(at);
                if let Some(h) = self.plain(&past, &n) {
                    let was = self.read(old, at);
                    let p = self.model("pushOff", &[ys, x.e, at.e, h]);
                    self.knows_same(p, v, &was);
                    return true;
                }
                match (self.plain(&n, at), self.plain(at, &n)) {
                    (Some(up), Some(down)) => {
                        let p = self.model("pushOn", &[ys, x.e, at.e, up, down]);
                        self.knows_same(p, v, &x);
                        return true;
                    }
                    (None, _) => open.push((n, at.clone())),
                    _ => {}
                }
                false
            }
            Write::Pop(old) => {
                let (ys, n) = (self.seqs[old].0, self.count(old));
                let past = self.next(at);
                let past = self.next(&past);
                match self.plain(&past, &n) {
                    Some(h) => {
                        let was = self.read(old, at);
                        let p = self.model("popOff", &[ys, at.e, h]);
                        self.knows_same(p, v, &was);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    /// Reads each quantified fact over array `a` at `at`, the index of atom
    /// `i`.
    fn instances(&mut self, a: usize, i: usize, at: &Val, open: &mut Vec<(Val, Val)>) {
        for f in 0..self.facts.len() {
            if self.said.contains(&(f, i)) {
                continue;
            }
            let (h, fact) = self.facts[f].clone();
            match fact {
                Fact::Elems(b, (lo, hi)) if a == b => {
                    self.said.push((f, i));
                    let p = self.apps(h, &[at.e]);
                    let v = self.read(a, at);
                    let (lo, hi) = (self.int(lo), self.int(hi - 1));
                    let (l, r) = (self.side(0, p), self.side(1, p));
                    self.knows(l, &lo, &v);
                    self.knows(r, &v, &hi);
                }
                Fact::Every(q, s, given) if q.k != Quant::NONE && !q.any => {
                    // `k` where the body reads `a` at `k`.
                    let over = q
                        .body
                        .iter()
                        .any(|p| p.ts.keys().flatten().any(|c| self.reads_at(*c, q.k, a, &s)));
                    // The steps read off a claim of neighbours say all of it,
                    // and reading it at each value it names would walk down
                    // the array.
                    let stepped = self.said.contains(&(f, OPENED));
                    if stepped && self.link(f).is_some_and(|(_, l)| l.whole) {
                        if over && self.in_range(&q, &s, given.as_ref(), at, open).is_some() {
                            self.said.push((f, i));
                        }
                        continue;
                    }
                    if over && self.instance(h, &q, &s, given.as_ref(), at, open).is_some() {
                        self.said.push((f, i));
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether atom `c` of a claim reads array `a` of `s` at local `k`.
    fn reads_at(&self, c: usize, k: usize, a: usize, s: &State) -> bool {
        if let Some((_, x, y)) = model::rel_parts(c) {
            return self.reads_at(x, k, a, s) || self.reads_at(y, k, a, s);
        }
        match model::atomic(c) {
            Atomic::Read { a: b, r: 1, j } if j == k => {
                self.array(b).is_some_and(|b| s.arrays[b] == a)
            }
            _ => false,
        }
    }

    /// What a proof of `q` at `s` takes to say its body at `at`, and what
    /// its locals are: its guards, `at`, and that its range holds `at`.
    #[allow(clippy::type_complexity)]
    fn in_range(
        &mut self,
        q: &Quant,
        s: &State,
        given: Option<&Val>,
        at: &Val,
        open: &mut Vec<(Val, Val)>,
    ) -> Res<(Vec<(usize, Val)>, Vec<ExprId>)> {
        let binds: Vec<(usize, Val)> = given.map(|v| (self.r, v.clone())).into_iter().collect();
        let mut args = self.guards(q, s, &binds, open)?;
        let (lo, hi) = (self.bound(&q.lo, s, &binds)?, self.bound(&q.hi, s, &binds)?);
        let next = self.next(at);
        args.push(at.e);
        args.push(self.asked(&lo, at, open)?);
        args.push(self.asked(&next, &hi, open)?);
        Some((binds, args))
    }

    /// Reads `h`, a proof of `q` at `s`, at `at`.
    pub(super) fn instance(
        &mut self,
        h: ExprId,
        q: &Quant,
        s: &State,
        given: Option<&Val>,
        at: &Val,
        open: &mut Vec<(Val, Val)>,
    ) -> Res<()> {
        let (mut binds, args) = self.in_range(q, s, given, at, open)?;
        let p = self.apps(h, &args);
        binds.push((q.k, at.clone()));
        self.reads_body(p, q, s, &binds)
    }

    /// `a <= b` as a sum of the orders the facts state.
    pub(super) fn linear(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        let reach = (self.reach)(self.ob).min(Reach::Ring);
        let goal = b.poly.plus(&a.poly, -1);
        // Only a fact that shares atoms with the goal, through others or not,
        // helps show it.
        let (from, hs) = self.near(goal.ts.keys().cloned().collect(), self.facts.len());
        self.work += hs.len() + 1;
        let (mu, uses) = vcgen::scaled(&hs, &goal, reach)?;
        self.sum(a, b, mu, &uses, &from, &hs)
    }

    /// `a <= b` from facts that contradict each other.
    pub(super) fn void(&mut self, a: &Val, b: &Val) -> Res<ExprId> {
        // The facts before `quiet` agree, so one after them has a part in
        // any contradiction.
        let reach = (self.reach)(self.ob).min(Reach::Ring);
        let new = std::mem::replace(&mut self.quiet, self.facts.len());
        if new == self.facts.len() {
            return None;
        }
        let seen = (self.differences().filter(|(i, _)| *i >= new))
            .flat_map(|(_, d)| d.ts.keys().cloned())
            .collect();
        let (from, hs) = self.near(seen, new);
        self.work += hs.len() + 1;
        let (_, uses) = vcgen::scaled(&hs, &Poly::constant(-1), reach)?;
        self.quiet = new;
        self.sum(a, b, 0, &uses, &from, &hs)
    }

    /// The proof of any `p` from facts that contradict each other.
    pub(super) fn never(&mut self, p: ExprId) -> Res<ExprId> {
        // A walk that only names its obligations meets each of them.
        if self.naming {
            return None;
        }
        let (zero, one) = (self.num(0), self.num(1));
        let below = self.void(&one, &zero)?;
        let floor = self.plain(&zero, &zero)?;
        Some(self.model("floorNever", &[zero.e, p, floor, below]))
    }

    /// The orders that share a product of atoms with `seen`, through others
    /// or not, and those from fact `new` on: the fact of each and its
    /// difference.
    fn near(
        &self,
        seen: std::collections::BTreeSet<Vec<usize>>,
        new: usize,
    ) -> (Vec<usize>, Vec<Rc<Poly>>) {
        let hs: Vec<(usize, &Rc<Poly>)> = self.differences().collect();
        // Most terms are one atom, which a table answers for.
        let mut atoms = Seen::default();
        let mut products: vyrn_logic::FxSet<&[usize]> = Default::default();
        for m in &seen {
            match m[..] {
                [x] => atoms.add(x),
                _ => _ = products.insert(m),
            }
        }
        let mut used: Vec<bool> = hs.iter().map(|(i, _)| *i >= new).collect();
        loop {
            let before = atoms.met.len() + products.len();
            for ((_, h), used) in hs.iter().zip(&mut used) {
                let meets = |m: &Vec<usize>| match m[..] {
                    [x] => atoms.has(x),
                    _ => products.contains(&m[..]),
                };
                if !*used && h.ts.keys().any(meets) {
                    *used = true;
                    for m in h.ts.keys() {
                        match m[..] {
                            [x] => atoms.add(x),
                            _ => _ = products.insert(m),
                        }
                    }
                }
            }
            if atoms.met.len() + products.len() == before {
                break;
            }
        }
        (hs.into_iter().zip(used))
            .filter_map(|((i, h), used)| used.then(|| (i, h.clone())))
            .unzip()
    }

    /// `a <= b` from `mu` times it as the sum `uses` of the facts `from`,
    /// which state `hs`, or from a sum below 0 where `mu` is 0.
    pub(super) fn sum(
        &mut self,
        a: &Val,
        b: &Val,
        mu: i128,
        uses: &vcgen::PCert,
        from: &[usize],
        hs: &[Rc<Poly>],
    ) -> Res<ExprId> {
        let goal = b.poly.plus(&a.poly, -1);
        let mut spare = match mu {
            0 => -1,
            mu => mu.checked_mul(goal.c)?.checked_add(mu - 1)?,
        };
        let mut weights = Vec::new();
        let mut used = Vec::new();
        for (k, of) in uses {
            let &[i] = &of[..] else { return None };
            spare = spare.checked_sub(k.checked_mul(hs[i].c)?)?;
            weights.push(self.lg.nat_wide(u128::try_from(*k).ok()?));
            used.push(self.facts[from[i]].clone());
        }
        let spare = self.lg.nat_wide(u128::try_from(spare).ok()?);
        let times = self.lg.nat_wide(mu as u128);
        let nat = self.lg.k(vyrn_logic::NAT[0], 0);
        let weights = self.items(nat, &weights);
        let cert = self
            .lg
            .app("std.logic.arithmetic.Cert.Sum", 0, &[weights, times, spare]);
        // The context: the atoms the certificate reads, in the order met.
        let mut ctx: Vec<usize> = Vec::new();
        let mut claims = self.lg.app("std.logic.arithmetic.Claims.NoClaims", 0, &[]);
        let mut proof = (self.n.truth, self.n.refl);
        for (x, f) in used.iter().rev() {
            let Fact::Le(l, h, _) = f else { return None };
            let (sl, sh) = (
                self.signed(&l.shape, &mut ctx),
                self.signed(&h.shape, &mut ctx),
            );
            claims = self
                .lg
                .app("std.logic.arithmetic.Claims.Claim", 0, &[sl, sh, claims]);
            let p = self.le(l.e, h.e);
            proof = (self.both(p, proof.0), self.pair(p, proof.0, *x, proof.1));
        }
        let (sa, sb) = (
            self.signed(&a.shape, &mut ctx),
            self.signed(&b.shape, &mut ctx),
        );
        let ctx: Vec<ExprId> = ctx.iter().map(|i| self.atoms[*i].0).collect();
        let ctx = self.items(self.n.int, &ctx);
        let args = [ctx, claims, sa, sb, cert, self.n.refl, proof.1];
        Some(self.lg.app("std.logic.arithmetic.claimsGive", 0, &args))
    }

    fn signed(&mut self, s: &Shape, ctx: &mut Vec<usize>) -> ExprId {
        let two = |w: &mut Self, name: &str, a: &Shape, b: &Shape, ctx: &mut Vec<usize>| {
            let (a, b) = (w.signed(a, ctx), w.signed(b, ctx));
            w.lg.app(&format!("std.logic.arithmetic.Signed.{name}"), 0, &[a, b])
        };
        let whole = |w: &mut Self, name: &str, n: u128| {
            let n = w.lg.nat_wide(n);
            let t = w.lg.app(name, 0, &[n]);
            w.lg.app("std.logic.arithmetic.Signed.Whole", 0, &[t])
        };
        match s {
            Shape::Num(n) => whole(self, "std.logic.arithmetic.Term.Num", *n),
            Shape::Atom(i) => {
                let at = ctx.iter().position(|j| j == i).unwrap_or_else(|| {
                    ctx.push(*i);
                    ctx.len() - 1
                });
                whole(self, "std.logic.arithmetic.Term.Atom", at as u128)
            }
            Shape::Plus(a, b) => two(self, "Total", a, b, ctx),
            Shape::Minus(a, b) => two(self, "Minus", a, b, ctx),
            Shape::Times(a, b) => two(self, "Product", a, b, ctx),
        }
    }
}
