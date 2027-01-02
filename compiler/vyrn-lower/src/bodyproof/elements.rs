//! Arrays by element: which reads a write leaves alone, and which index is which.

use super::*;

impl<'a> Walk<'a> {
    /// Whether the walk names the goal's row and goes on where no search
    /// shows it. No build runs a proof row, so that one is shown.
    fn names_row(&self) -> bool {
        let runs = matches!(self.ob, Ob::Check(rule) if rule.runs());
        self.every && runs && self.row.is_some()
    }

    /// Whether a goal of the same check row failed before.
    pub(super) fn named(&self) -> bool {
        self.names_row() && self.failed.iter().any(|m| m.row == self.row)
    }

    /// Notes that no search shows `goal`, and stands in for its proof where
    /// it is a candidate's. Any other ends the walk: with fewer candidates
    /// there is only less to show it from.
    pub(super) fn misses(
        &mut self,
        given: usize,
        needs: Option<&Poly>,
        goal: impl Fn(&mut Self) -> String,
    ) -> Res<ExprId> {
        let miss = |w: &Self, goal: String, breaks| Miss {
            ob: w.ob,
            row: w.row,
            nth: w.nth,
            goal,
            breaks,
        };
        if let Ob::Inv {
            n, cand: Some(j), ..
        } = self.ob
        {
            self.lost.insert((n, j));
            self.failed.push(miss(self, String::new(), Vec::new()));
            return Some(self.n.refl);
        }
        if self.every {
            self.failed.push(miss(self, String::new(), Vec::new()));
            return self.names_row().then_some(self.n.refl);
        }
        // Spelled once to learn which atoms it reads, then with each value of
        // one name told from the others.
        self.apart.clear();
        self.spells.take();
        self.telling(given);
        goal(self);
        self.tell_apart();
        let hyps = self.telling(given);
        let goal = goal(self);
        let goal = match hyps.is_empty() {
            true => goal,
            false => format!("{} |- {goal}", hyps.join(", ")),
        };
        let breaks = needs.map(|p| self.breaks(given, p)).unwrap_or_default();
        self.failed.push(miss(self, goal, breaks));
        None
    }

    /// Values of the words and lengths that decide `0 <= needs` which keep
    /// the first `given` facts and break it; empty where the search finds
    /// none, or where a fact that decides it reads anything else or is
    /// quantified.
    fn breaks(&self, given: usize, needs: &Poly) -> Vec<(String, i128)> {
        let every = |(_, f): &(ExprId, Fact)| matches!(f, Fact::Every(..));
        if self.facts[..given].iter().any(every) {
            return Vec::new();
        }
        let plain = |i: &usize| matches!(self.atoms[*i].1, What::Word | What::Count(_));
        let mut read: Vec<usize> = Vec::new();
        let add = |p: &Poly, read: &mut Vec<usize>| {
            for i in p.ts.keys().flatten() {
                if !read.contains(i) {
                    read.push(*i);
                }
            }
        };
        add(needs, &mut read);
        // Each fact, and whether it is an order or says two values differ.
        let facts: Vec<(Poly, bool)> = (self.facts[..given].iter())
            .filter_map(|(_, f)| match f {
                Fact::Le(.., d) => Some(((**d).clone(), true)),
                Fact::Apart(a, b) => Some((b.poly.plus(&a.poly, -1), false)),
                Fact::Every(..) | Fact::Steps(..) | Fact::Elems(..) => None,
            })
            .collect();
        loop {
            let before = read.len();
            for (p, _) in &facts {
                if p.ts.keys().flatten().any(|i| read.contains(i)) {
                    add(p, &mut read);
                }
            }
            if read.len() == before {
                break;
            }
        }
        if read.len() > WITNESS || !read.iter().all(plain) {
            return Vec::new();
        }
        let facts: Vec<&(Poly, bool)> = (facts.iter())
            .filter(|(p, _)| p.ts.keys().flatten().any(|i| read.contains(i)))
            .collect();
        let values: Vec<Vec<i128>> = (read.iter())
            .map(|x| {
                let mut out = vec![0, 1, 2, 3, -1, 10];
                for (p, _) in &facts {
                    let mut ts = p.ts.iter();
                    if let (Some((m, k)), None) = (ts.next(), ts.next()) {
                        if m[..] == [*x] {
                            let edge = -p.c / k;
                            out.extend([edge - 1, edge, edge + 1]);
                        }
                    }
                }
                let length = match self.atoms[*x].1 {
                    What::Count(_) => true,
                    _ => self.word_of.get(x).is_some_and(|x| (self.length)(*x)),
                };
                if length {
                    // No array is longer, whatever the facts leave open.
                    out.iter_mut().for_each(|v| *v = (*v).clamp(0, LENGTHS));
                }
                let mut seen = QuickSet::default();
                out.retain(|v| seen.insert(*v));
                out
            })
            .collect();
        // Whether the facts whose atoms the first `n` of `read` are hold.
        let keeps = |env: &[i128]| {
            let at = |i: usize| read.iter().position(|x| *x == i).and_then(|k| env.get(k));
            let eval = |p: &Poly| {
                (p.ts.iter()).try_fold(p.c, |sum, (m, k)| {
                    let m = (m.iter()).try_fold(*k, |v, i| v.checked_mul(*at(*i)?))?;
                    sum.checked_add(m)
                })
            };
            let part = env.len() < read.len();
            let holds = |(p, le): &&(Poly, bool)| {
                eval(p).map_or(part, |v| if *le { v >= 0 } else { v != 0 })
            };
            facts.iter().copied().all(|f| holds(&f)) && (part || eval(needs).is_some_and(|v| v < 0))
        };
        let (mut env, mut next, mut tries) = (Vec::new(), vec![0; read.len() + 1], 0);
        while env.len() < read.len() {
            let k = env.len();
            tries += 1;
            let Some(v) = values[k].get(next[k]).filter(|_| tries <= TRIED) else {
                if tries > TRIED || env.pop().is_none() {
                    return Vec::new();
                }
                next[k] = 0;
                continue;
            };
            next[k] += 1;
            env.push(*v);
            if !keeps(&env) {
                env.pop();
            }
        }
        let out: Vec<(String, i128)> = (read.iter().zip(env))
            .map(|(i, v)| (self.spelled(*i), v))
            .collect();
        match out.iter().any(|(name, _)| name == ANY) {
            true => Vec::new(),
            false => out,
        }
    }

    /// Gives each value a name held and has been written over a spelling of
    /// its own, among the atoms last spelled: `old(x)` for the one it had where
    /// the body starts and `earlier(x)` for any other, once per later value.
    fn tell_apart(&mut self) {
        // A word or an array is older the sooner the walk met it.
        let age = |w: &Self, i: usize| match w.atoms[i].1 {
            What::Word => Some((i, i < w.entry.0)),
            What::Count(a) | What::At(a, _) => Some((a, a < w.entry.1)),
            _ => None,
        };
        let spelled = self.spells.take();
        // An element's name reads its index's, so it is told apart after.
        let (reads, plain): (Vec<_>, Vec<_>) =
            (spelled.into_iter()).partition(|i| matches!(self.atoms[*i].1, What::At(..)));
        for atoms in [plain, reads] {
            let mut of: BTreeMap<String, Vec<(usize, bool, usize)>> = BTreeMap::new();
            for i in atoms {
                if let Some((at, entry)) = age(self, i) {
                    let name = self.spelled(i);
                    of.entry(name).or_default().push((at, entry, i));
                }
            }
            of.remove(ANY);
            for (name, mut values) in of {
                values.sort_unstable();
                for (later, (_, entry, i)) in values.into_iter().rev().enumerate().skip(1) {
                    let name = match entry {
                        true => format!("old({name})"),
                        false => (0..later).fold(name.clone(), |n, _| format!("earlier({n})")),
                    };
                    self.apart.insert(i, name);
                }
            }
        }
    }

    /// Notes the obligation the walk shows, and answers whether naming it is
    /// all there is to do.
    pub(super) fn names(&mut self) -> bool {
        if !self.met.contains(&self.ob) {
            self.met.push(self.ob);
        }
        self.naming
    }

    /// `q` at `s` in Vyrn, an `any` claim over one name.
    pub(super) fn claimed(&mut self, q: &Quant, s: &State, binds: &[(usize, Val)]) -> String {
        let k = self.local(self.n.int);
        let k = self.atom(k, What::Word);
        self.names_word(&k, q.k);
        let mut bound = |p: &Poly| self.bound(p, s, binds).map(|v| self.sum_of(&v.poly));
        let (lo, hi) = (bound(&q.lo), bound(&q.hi));
        let mut binds = binds.to_vec();
        binds.push((q.k, k));
        let mut body = Vec::new();
        for p in &q.body {
            if let Some((l, h)) = self.sides(p, s, &binds) {
                body.push(self.order(&h.poly.plus(&l.poly, -1)));
            }
        }
        let k = (self.say)(Part::Word(q.k)).unwrap_or_default();
        let [lo, hi] = [lo, hi].map(|v| v.unwrap_or_else(|| ANY.into()));
        format!("any({k} in {lo}..{hi}, {})", body.join(" && "))
    }

    /// The orders of the first `given` facts that tell a reader something, in
    /// Vyrn: none a stronger one gives, that every value of a type satisfies,
    /// or that is of a comparison's own value.
    fn telling(&self, given: usize) -> Vec<String> {
        const RANGE: u128 = i64::MAX as u128;
        let mut names: Vec<String> = Vec::new();
        let mut told: Vec<(Poly, &Poly)> = Vec::new();
        for (p, f) in &self.facts[..given] {
            let Fact::Le(.., d) = f else {
                continue;
            };
            let flag = |i: &usize| matches!(self.atoms[*i].1, What::Flag(..));
            if self.typing.contains(p) || d.ts.keys().flatten().any(flag) {
                continue;
            }
            let mut read = Poly::constant(d.c);
            for (m, k) in &d.ts {
                let mut one = Poly::constant(0);
                let mut m: Vec<usize> = (m.iter())
                    .map(|i| {
                        let name = self.spelled(*i);
                        names.iter().position(|n| *n == name).unwrap_or_else(|| {
                            names.push(name);
                            names.len() - 1
                        })
                    })
                    .collect();
                m.sort_unstable();
                one.ts.insert(m, *k);
                read = read.plus(&one, 1);
            }
            if read.ts.is_empty() || read.c.unsigned_abs() >= RANGE {
                continue;
            }
            match told.iter_mut().find(|(q, _)| q.ts == read.ts) {
                Some((q, _)) if q.c <= read.c => {}
                Some(weaker) => *weaker = (read, d),
                None => told.push((read, d)),
            }
        }
        // Two orders, each the other way round, are one equation.
        let turned = |i: usize| {
            let back = told[i].0.scale(-1);
            told.iter().position(|(q, _)| *q == back)
        };
        (0..told.len())
            .filter_map(|i| match turned(i) {
                None => Some(self.order(told[i].1)),
                Some(j) => (i < j).then(|| self.equation(told[i].1)),
            })
            .collect()
    }

    /// `0 <= l` in Vyrn, each side with no negative term.
    pub(super) fn order(&self, l: &Poly) -> String {
        if let Some(d) = l.parted() {
            return self.compared(&d, "!=");
        }
        let (more, less) = self.sides_of(l);
        match (more.is_empty(), less.is_empty()) {
            (true, true) => format!("{} >= 0", l.c),
            (false, true) => format!("{more} >= {}", -l.c),
            (true, false) => format!("{less} <= {}", l.c),
            (false, false) => match l.c {
                0 => format!("{more} >= {less}"),
                -1 => format!("{more} > {less}"),
                c if c < 0 => format!("{more} >= {less} + {}", -c),
                c => format!("{less} <= {more} + {c}"),
            },
        }
    }

    /// `l == 0` in Vyrn, each side with no negative term.
    fn equation(&self, l: &Poly) -> String {
        self.compared(l, "==")
    }

    /// `l` compared by `op` with zero in Vyrn, each side with no negative term.
    fn compared(&self, l: &Poly, op: &str) -> String {
        let (more, less) = self.sides_of(l);
        match (more.is_empty(), less.is_empty()) {
            (_, true) => format!("{more} {op} {}", -l.c),
            (true, false) => format!("{less} {op} {}", l.c),
            (false, false) => match l.c {
                0 => format!("{more} {op} {less}"),
                c if c < 0 => format!("{more} {op} {less} + {}", -c),
                c => format!("{less} {op} {more} + {c}"),
            },
        }
    }

    /// The terms `l` adds and those it takes away, each a sum in Vyrn.
    fn sides_of(&self, l: &Poly) -> (String, String) {
        let part = |more: bool| {
            let mut p = l.clone();
            p.ts.retain(|_, k| (*k > 0) == more);
            self.terms(&p.scale(if more { 1 } else { -1 }))
        };
        (part(true), part(false))
    }

    /// `l` in Vyrn.
    pub(super) fn sum_of(&self, l: &Poly) -> String {
        match (self.terms(l), l.c) {
            (terms, c) if terms.is_empty() => format!("{c}"),
            (terms, 0) => terms,
            (terms, c) if c < 0 => format!("{terms} - {}", -c),
            (terms, c) => format!("{terms} + {c}"),
        }
    }

    fn terms(&self, l: &Poly) -> String {
        let mut out = String::new();
        for (m, k) in &l.ts {
            out += match (out.is_empty(), *k < 0) {
                (true, true) => "-",
                (true, false) => "",
                (false, true) => " - ",
                (false, false) => " + ",
            };
            if k.abs() != 1 {
                out += &format!("{} * ", k.abs());
            }
            let m: Vec<String> = m.iter().map(|x| self.spelled(*x)).collect();
            out += &m.join(" * ");
        }
        out
    }
}
