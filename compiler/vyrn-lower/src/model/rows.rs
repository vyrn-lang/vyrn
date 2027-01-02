//! One row of a body as statements.

use super::*;

impl Arrays<'_> {
    /// `0 <= p` where the invariant's atom `o`, a predicate of one array,
    /// holds: of its ghost's slot.
    fn ghost_atom(&self, o: &Opaque) -> Result<Poly, Unfit> {
        let Head::Call(callee, ts) = &o.head else {
            return Err("an invariant's atom other than a call");
        };
        let start = |n: Name| self.body.starts.iter().find(|(_, s)| *s == n);
        if let [x, y] = &o.args[..] {
            let of = |t: &Term| match t {
                Term::Side(s) => match s.alone()? {
                    Operand {
                        of: Val::Name(n),
                        part: None,
                    } => Some(*n),
                    _ => None,
                },
                _ => None,
            };
            let whole = of(x).zip(of(y)).filter(|(x, y)| {
                start(*y).is_some_and(|(p, _)| p == x) && self.root[x.index()] == x.index()
            });
            if let Some((x, _)) = whole {
                let fns = &self.body.implied_fns;
                let g = since_slot(o, x.index(), self.slots, fns, self.ghosts)?;
                return Ok(match o.neg {
                    true => Poly::var(g, -1),
                    false => Poly::var(g, 1).shift(-1),
                });
            }
        }
        let [Term::Side(side)] = &o.args[..] else {
            return Err("an invariant's call of other than one array");
        };
        let Some(Operand {
            of: Val::Name(n),
            part: None,
        }) = side.alone()
        else {
            return Err("an invariant's call of other than one array");
        };
        if !self.array(*n) {
            return Err("an invariant's call of other than one array");
        }
        let g = (self.body.implied_fns.iter()).find(|(f, ..)| f == callee);
        let solved = |ps: &[String]| -> Vec<(String, Bound)> {
            ps.iter().cloned().zip(ts.iter().cloned()).collect()
        };
        let k = g.and_then(|(_, g, ps)| self.slots.call(*g, &solved(ps)));
        let k = k.ok_or("an invariant's call of a predicate with no clause")?;
        // The first build only learns the ghost; its slot comes later.
        let g = self.ghosts.slot(k, self.root[n.index()]).unwrap_or(0);
        Ok(match o.neg {
            true => Poly::var(g, -1),
            false => Poly::var(g, 1).shift(-1),
        })
    }

    /// A call of law `l` on `args` at `solved`: its step, run on the
    /// caller's names, with its implications assumed. Each atom of a premise
    /// that reads `old(..)` is set before the step, every other after it.
    fn law(
        &mut self,
        l: &vyrn_frontend::core::Law,
        args: &[Passed],
        solved: &[(String, Bound)],
    ) -> Result<Stmt, Unfit> {
        let name = |k: usize| match args.get(k) {
            Some((Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)), _)) => Ok(*n),
            _ => Err("a law's argument other than a name"),
        };
        let params = args.len();
        let step = match l.step {
            vyrn_frontend::core::Step::Push(a, v) => {
                let v = name(v)?;
                if self.array(v) || self.whole(v) {
                    return Err("a law's push of other than a word");
                }
                if self.view(name(a)?).is_some() {
                    return Err("a law's push onto an array whose elements no slot holds");
                }
                Stmt::Push(self.root[name(a)?.index()], Ex::Var(v.index()))
            }
            vyrn_frontend::core::Step::Pop(a)
                if self.slots.records(self.root[name(a)?.index()]) =>
            {
                return Err("a law's pop of an array of records")
            }
            vyrn_frontend::core::Step::Pop(a) if self.view(name(a)?).is_some() => {
                return Err("a law's pop of an array whose elements no slot holds")
            }
            vyrn_frontend::core::Step::Pop(a) => Stmt::Pop(self.root[name(a)?.index()]),
            vyrn_frontend::core::Step::Hold => Stmt::Block(Vec::new()),
        };
        let root = |n: Name| Val::Name(Name(self.root[n.index()] as u32));
        let mut names = Vec::new();
        for k in 0..params {
            names.push(root(name(k)?));
        }
        // The result (none: a law answers `Unit`), each parameter, then
        // `old(..)` of each.
        let by = |n: usize| match n.checked_sub(1) {
            None => None,
            Some(k) => names.get(k % params.max(1)).cloned(),
        };
        let old = |o: &Opaque| (1 + params..1 + 2 * params).any(|n| o.reads(Name(n as u32)));
        let stepped = match l.step {
            vyrn_frontend::core::Step::Push(a, _) | vyrn_frontend::core::Step::Pop(a) => Some(a),
            vyrn_frontend::core::Step::Hold => None,
        };
        let mixed = |o: &Opaque| old(o) && stepped.is_some_and(|a| o.reads(Name(1 + a as u32)));
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let mut next = self.slots.law;
        let fns = &self.body.implied_fns;
        let mut assumed = Vec::new();
        for i in law_implied(l, solved) {
            let mut held = |st: &Stated, out: &mut Vec<Stmt>| -> Result<Held, Unfit> {
                if mixed(&st.atom) {
                    return Err("an atom of both `old(..)` and a parameter as it ends");
                }
                let o = st.atom.with(&by).ok_or("a law's atom over its result")?;
                clause_atom(&o, self.slots, fns, self.ghosts, &mut next, out)
            };
            let mut when = Vec::new();
            for st in &i.when {
                let out = if old(&st.atom) {
                    &mut before
                } else {
                    &mut after
                };
                when.push(held(st, out)?);
            }
            let mut inner = Vec::new();
            let then = (i.then.iter())
                .map(|st| held(st, &mut inner))
                .collect::<Result<Vec<_>, _>>()?;
            // The conclusion is assumed under its premises as one guarded
            // fact, not as a branch: a branch would copy the rest of the
            // body's goals into each case of every law's call.
            assumed.extend(inner);
            assumed.push(Stmt::Assume(
                Vec::new(),
                vec![Quant::plain(
                    then.into_iter().flat_map(|h| h.polys).collect(),
                    when.into_iter().flat_map(|h| h.polys).collect(),
                )],
            ));
        }
        Ok(Stmt::Block(
            (before.into_iter())
                .chain([step])
                .chain(after)
                .chain(assumed)
                .collect(),
        ))
    }

    /// A measure's row: where a turn starts, `m >= 0`, then `m` kept in the
    /// loop's measure slot; where a turn ends, `m >= 0` and `m` below the
    /// kept value, so the proof shows the measure falls.
    fn measure(&self, atoms: &[Atom], rule: Raises, row: Site) -> Result<Stmt, Unfit> {
        let Raises::Measure { line, start } = rule else {
            return Err("a measure row of another rule");
        };
        let ([a], Some(x)) = (atoms, self.slots.measure(line)) else {
            return Err("a measure of more than one comparison");
        };
        let mut polys = atom_polys(a, self.slots).ok_or("a measure outside the fragment")?;
        let m = (side_poly(&a.l, self.slots, None).zip(side_poly(&a.r, self.slots, None)))
            .map(|(l, r)| l.plus(&r, -1))
            .ok_or("a measure outside the fragment")?;
        if start {
            let at = (side_ex(&a.l, self.slots).zip(side_ex(&a.r, self.slots)))
                .map(|(l, r)| Ex::Op(Calc::Sub, vec![l, r]))
                .ok_or("a measure outside the fragment")?;
            return Ok(Stmt::Block(vec![
                Stmt::Check(polys, rule, vec![row]),
                Stmt::Set(x, at),
            ]));
        }
        polys.push(Poly::var(x, 1).plus(&m, -1).shift(-1));
        Ok(Stmt::Check(polys, rule, vec![row]))
    }

    fn array(&self, n: Name) -> bool {
        self.slots.array(n.index())
    }

    /// The call of `g` at `solved` on `args` into local `n`: its value is
    /// any its window holds, of which the callee's clause holds.
    fn call(
        &self,
        n: usize,
        g: FnId,
        solved: &[(String, Bound)],
        args: &[Passed],
    ) -> Result<Stmt, Unfit> {
        let k = self.slots.call(g, solved).ok_or("a call")?;
        let (mut arrays, mut words, mut slot) = (Vec::new(), Vec::new(), Vec::new());
        for (a, _) in args {
            let Arg::Val(Val::Name(m)) = a else {
                return Err("a call on other than names it reads");
            };
            if self.whole(*m) || !self.slots.array(m.index()) && self.slots.list(m.index()) {
                return Err("a call on a record, a sum or an array of records or arrays");
            }
            if self.view(*m).is_some() {
                return Err("a call on an element of an array of arrays");
            }
            if matches!(self.slots.kind(m.index()), Kind::Opaque) {
                return Err("a call on a value the model holds nothing of");
            }
            if self.array(*m) {
                arrays.push(self.root[m.index()]);
                slot.push(self.root[m.index()]);
            } else {
                words.push(m.index());
                slot.push(m.index());
            }
        }
        // Each atom the callee requires of its parameters holds at the call.
        let mut checks = Vec::new();
        if let Some((_, need)) = self.body.requires.iter().find(|(h, _)| *h == g) {
            let by = |k: usize| match args.get(k)? {
                (Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)), _) => {
                    Some(Val::Name(Name(self.root[n.index()] as u32)))
                }
                (Arg::Val(v), _) => Some(v.clone()),
                _ => None,
            };
            let mut next = self.slots.law;
            for st in need {
                let o = at_solved(st, solved)
                    .atom
                    .with(&by)
                    .ok_or("a requirement over a part")?;
                let fns = &self.body.implied_fns;
                let h = clause_atom(&o, self.slots, fns, self.ghosts, &mut next, &mut checks)?;
                checks.push(Stmt::Check(h.polys, Raises::Clause, Vec::new()));
            }
        }
        let e = Ex::Call(k, arrays, words);
        let e = match self.slots.bounds.get(n).copied().flatten() {
            Some((lo, hi)) => Ex::Fit(lo, (hi - lo) as u128, Box::new(e)),
            None => e,
        };
        let at = |p: Name| match p.index().checked_sub(1) {
            None => Some(n),
            Some(j) => slot.get(j).copied(),
        };
        let c = &self.slots.calls[k];
        let quants = (c.post.iter())
            .map(|q| quant(q, self.slots, &at, &c.solved))
            .collect::<Option<Vec<_>>>()
            .ok_or("a call whose clause is outside the fragment")?;
        checks.extend([Stmt::Set(n, e), Stmt::Assume(Vec::new(), quants)]);
        Ok(Stmt::Block(checks))
    }

    pub(super) fn whole(&self, n: Name) -> bool {
        self.slots.whole(n.index())
    }

    pub(super) fn val(&self, v: &Val) -> Result<Ex, Unfit> {
        val(v, self.slots, None)
    }

    /// Value `v` set into slot `x`: a literal reads in the slot's window.
    fn val_at(&self, v: &Val, x: usize) -> Result<Ex, Unfit> {
        val(v, self.slots, self.slots.slot_window(x))
    }

    /// The slot of field `f` of the record `p` names.
    fn field(&self, p: &Place, f: &str) -> Result<usize, Unfit> {
        let (n, prefix) = path(p).ok_or("a field of a place other than a name's")?;
        (self.slots.field(n.index(), &format!("{prefix}{f}")))
            .ok_or("a field of a name other than a record")
    }

    /// Each field of record name `r` with the slot of the same field of the
    /// record at `p`'s field `f`, a record in a record.
    fn sub_fields(&self, p: &Place, f: &str, r: Name) -> Result<Vec<(usize, usize)>, Unfit> {
        let (n, prefix) = path(p).ok_or("a field of a place other than a name's")?;
        let at = format!("{prefix}{f}.");
        (self.slots.fields(r.index()))
            .map(|(x, g)| {
                let y = self.slots.field(n.index(), &format!("{at}{}", g.name));
                Ok((x, y.ok_or("a record of a type other than its field's")?))
            })
            .collect()
    }

    /// Each part of `to`, a record or a sum, set from the same part of `m`.
    fn copy(&self, to: usize, m: Name) -> Stmt {
        let from = self
            .slots
            .parts(m.index())
            .into_iter()
            .map(|(y, _)| Ex::Var(y));
        let parts = self.slots.parts(to).into_iter();
        Stmt::Block(parts.zip(from).map(|((x, _), e)| Stmt::Set(x, e)).collect())
    }

    /// The switch on sum name `on` over `arms`, as a test of each tag in
    /// order: past the tests of the tags below `v`, `tag < v + 1` holds just
    /// where the tag is `v`, so each test is a comparison a proof reads,
    /// and the last tag needs none, as every value of a sum holds a tag of
    /// its variants ([`Slots::facts`]). A tag's branch sets the binders of
    /// the first arm that takes it from the variant's payloads and runs it.
    fn switch(&mut self, on: Name, arms: &[vyrn_frontend::core::Arm]) -> Result<Stmt, Unfit> {
        let Some((tag, variants)) = self.slots.sum(on.index()) else {
            return self.any_arm(on, arms);
        };
        let variants = variants.clone();
        let start = self.known.clone();
        let (from, mut every) = (self.sized.len(), None);
        let mut branches = Vec::with_capacity(variants.len());
        for (v, variant) in variants.iter().enumerate() {
            let (first, ps) = (tag + variant.past, &variant.held);
            let arm = (arms.iter())
                .find(|a| match a.test {
                    Test::Tag(t) => t == v as u64,
                    Test::Else => true,
                    Test::Holds(_) => false,
                })
                .ok_or("a switch that leaves a variant to a predicate")?;
            if arm.binds.len() > ps.len() || (arm.test == Test::Else && !arm.binds.is_empty()) {
                return Err("a switch arm binding past its variant's payloads");
            }
            let mut body: Vec<Stmt> = (arm.binds.iter().enumerate())
                .map(|(j, b)| Stmt::Set(b.index(), Ex::Var(first + j)))
                .collect();
            // A binder of a string or an array of words holds its length.
            for (b, p) in arm.binds.iter().zip(ps) {
                if let Some(e) = inner_elem(p) {
                    self.views[b.index()] = Some(e);
                }
            }
            self.known = start.clone();
            body.iter().for_each(|s| self.track(s));
            body.extend(self.arrives(&arm.binds));
            let skip = arm.reads(&Val::Name(on)).len();
            body.extend(self.rows(&arm.body[skip..])?);
            self.arm_sized(from, &mut every);
            branches.push(body);
        }
        self.sized.extend(every.unwrap_or_default());
        // An arm may pass an oracle's value through the test slot, which
        // would hide the tag's test from it.
        let test = self.spare();
        let mut out = branches.pop().ok_or("a switch on a sum of no variant")?;
        for (v, body) in branches.into_iter().enumerate().rev() {
            let below = Ex::Op(Calc::Lt, vec![Ex::Var(tag), Ex::Lit(v as i128 + 1)]);
            out = vec![Stmt::Set(test, below), Stmt::Ite(Ex::Var(test), body, out)];
        }
        Ok(Stmt::Block(out))
    }

    /// `then` of any value of window `w`, which the test slot holds first:
    /// a proof reads an oracle's value only where a set stores it.
    fn through_test(&self, w: Option<(i128, i128)>, then: impl Fn(Ex) -> Stmt) -> Stmt {
        let test = self.slots.test;
        Stmt::Block(vec![Stmt::Set(test, any(w)), then(Ex::Var(test))])
    }

    /// A switch on a value no slot holds: any one of `arms`, with its
    /// binders each any value of its type. A choice the oracle's Boolean
    /// makes picks the arm, so every arm's runs are the model's.
    fn any_arm(&mut self, on: Name, arms: &[vyrn_frontend::core::Arm]) -> Result<Stmt, Unfit> {
        let start = self.known.clone();
        let (from, mut every) = (self.sized.len(), None);
        let mut branches = Vec::with_capacity(arms.len());
        for arm in arms {
            self.known = start.clone();
            let mut body = Vec::new();
            for b in &arm.binds {
                body.push(
                    (self.havoc(*b, true)).ok_or("a binder of a switch the model cannot set")?,
                );
            }
            body.iter().for_each(|s| self.track(s));
            body.extend(self.arrives(&arm.binds));
            let skip = arm.reads(&Val::Name(on)).len();
            body.extend(self.rows(&arm.body[skip..])?);
            self.arm_sized(from, &mut every);
            branches.push(body);
        }
        self.sized.extend(every.unwrap_or_default());
        let mut out = branches.pop().ok_or("a switch of no arm")?;
        for body in branches.into_iter().rev() {
            out =
                vec![self.through_test(Some((0, 2)), |c| Stmt::Ite(c, body.clone(), out.clone()))];
        }
        self.known.clear();
        Ok(Stmt::Block(out))
    }

    /// The set of local `x` to operation `e`, as it wraps in the `m` values
    /// from `lo`: a step by a literal, a counter's, or by a name at least zero,
    /// a length, is exact where a test of its operand against the room the
    /// step leaves shows it fits, and any value elsewhere; any other operation
    /// any value. `None` for no such operation.
    fn wrapping(&self, x: usize, e: &Ex, (lo, m): (i128, u128)) -> Option<Stmt> {
        let hi = lo + m as i128 - 1;
        let every = (lo, hi);
        let wrapped = Stmt::Set(x, any(Some((lo, hi + 1))));
        let Ex::Op(op, args) = e else { return None };
        // Literals alone make one value, which wraps or does not.
        if let Some(c) = constant(e) {
            let c = (c - lo).rem_euclid(m as i128) + lo;
            return Some(Stmt::Set(x, Ex::Lit(c)));
        }
        // The model computes in `Int64`: a `UInt64` past it is any value.
        let hi = hi.min(MAX);
        let natural = |e: &Ex| matches!(e, Ex::Var(y) if self.natural.get(*y) == Some(&true));
        let le = |a, b| Ex::Op(Calc::Le, vec![a, b]);
        // `a + c` lies in `Int64` where `a <= hi - c` for `c >= 0`, and
        // `lo - c <= a` for `c < 0`.
        let by = |a: &Ex, c: i128| match c >= 0 {
            true => le(a.clone(), Ex::Lit(hi - c)),
            false => le(Ex::Lit(lo - c), a.clone()),
        };
        let room = match (*op, &args[..]) {
            // A step down from a `UInt64` may still be past `Int64`.
            (Calc::Sub, [a, Ex::Lit(c)]) if hi < every.1 && *c > 0 => {
                let within = [(Ex::Lit(lo + c), a.clone()), (a.clone(), Ex::Lit(hi + c))];
                return Some(Stmt::Block(self.exact_where(x, e, &within, every)));
            }
            (Calc::Add, [a, Ex::Lit(c)] | [Ex::Lit(c), a]) => by(a, *c),
            // A value at least zero has room for a step down, a length's last
            // index.
            (Calc::Sub, [a, Ex::Lit(c)]) if (lo..=0).contains(&-*c) && natural(a) => {
                return Some(Stmt::Set(x, e.clone()))
            }
            (Calc::Sub, [a, Ex::Lit(c)]) => by(a, -*c),
            // Two values at least zero differ by a value of a signed type.
            (Calc::Sub, [a, b]) if lo < 0 && natural(a) && natural(b) => {
                return Some(Stmt::Set(x, e.clone()))
            }
            (Calc::Sub, [a, b]) if natural(b) => {
                let least = Ex::Op(Calc::Add, vec![Ex::Lit(lo), b.clone()]);
                le(least, a.clone())
            }
            (Calc::Add, [a, b]) if natural(a) || natural(b) => {
                let (a, b) = if natural(b) { (a, b) } else { (b, a) };
                let most = Ex::Op(Calc::Sub, vec![Ex::Lit(hi), b.clone()]);
                le(a.clone(), most)
            }
            (Calc::Add | Calc::Sub, [a, b]) if self.mode == Mode::WrapsAll => {
                return Some(self.summed(x, e, *op == Calc::Add, a, b, every));
            }
            (Calc::Mul, [a, Ex::Lit(c)] | [Ex::Lit(c), a]) if *c > 0 => {
                let within = [
                    (Ex::Lit(-(-lo).div_euclid(*c)), a.clone()),
                    (a.clone(), Ex::Lit(hi.div_euclid(*c))),
                ];
                return Some(Stmt::Block(self.exact_where(x, e, &within, every)));
            }
            (Calc::Add | Calc::Sub | Calc::Mul | Calc::Neg, _) => return Some(wrapped),
            _ => return None,
        };
        // A slot no oracle's value passes through holds whether the step has
        // room, so `cmpF` resolves each branch on it.
        let test = self.spare();
        Some(Stmt::Block(vec![
            Stmt::Set(test, room),
            Stmt::Ite(Ex::Var(test), vec![Stmt::Set(x, e.clone())], vec![wrapped]),
        ]))
    }

    /// The rule of record name `r`'s type, where all it states is which of its
    /// fields are equally long.
    fn equal_columns(&self, r: Name) -> Option<Vec<Poly>> {
        let Type::Named(t) = &self.body.names[r.index()].ty else {
            return None;
        };
        let rule = self.contract?.types.get(t.as_str())?.predicate.as_ref()?;
        let pairs = vyrn_frontend::types::predicate_equal_lengths(rule);
        (pairs.len() == crate::elide::conjuncts(rule)).then_some(())?;
        let mut out = Vec::new();
        for (a, b) in pairs {
            let length = |f: &str| {
                let y = self.slots.field(r.index(), f)?;
                let y = if self.slots.list(y) { len_at(y)? } else { y };
                Some(Poly::var(y, 1))
            };
            let past = length(&a)?.plus(&length(&b)?, -1);
            out.extend([past.scale(-1), past]);
        }
        Some(out)
    }

    pub(super) fn rows(&mut self, ss: &[St]) -> Result<Vec<Stmt>, Unfit> {
        let mut out = Vec::with_capacity(ss.len());
        for s in ss {
            // A loop's head meets writes its turns make.
            if let (St::Loop { .. }, Some(_)) = (s, self.contract) {
                self.shown.fill(false);
            }
            out.extend(self.olds_kept(s));
            let row = match self.element(s).map_or_else(|| self.row(s), |s| Ok(Some(s))) {
                Ok(row) => row,
                Err(why) => {
                    self.whole = false;
                    Some(self.unread(s).ok_or(why)?)
                }
            };
            let row = match (row, s) {
                (Some(row), St::Check(c)) if self.kept && c.runs() || self.obliges() => {
                    Some(assumed_past(row))
                }
                (row, _) => row,
            };
            if self.obliges() {
                let checks = self.obliged(s);
                out.extend(checks);
            }
            // A loop tries each record name's invariants as its own.
            let row = match row {
                Some(Stmt::Loop {
                    inv,
                    quants,
                    body,
                    line,
                    mut heads,
                    mut elems,
                }) if self.contract.is_some() => {
                    let kept = (0..self.body.names.len()).flat_map(|x| self.invariant(x));
                    let (plain, every) = Quant::split(kept.collect(), self.slots.bound());
                    heads.extend(plain);
                    heads.extend(grown(&body, true));
                    elems.extend(every);
                    // The elements a slot's length has stay as many.
                    for a in self.fields.iter().chain(&self.fresh) {
                        heads.extend(tied(*a, *a));
                    }
                    Some(Stmt::Loop {
                        inv,
                        quants,
                        body,
                        line,
                        heads,
                        elems,
                    })
                }
                row => row,
            };
            let (before, after) = self.keeps_assumed(s);
            out.extend(before);
            if let Some(s) = row {
                self.track(&s);
                let grown = match self.kept && self.contract.is_some() {
                    true => grown(std::slice::from_ref(&s), false),
                    false => Vec::new(),
                };
                out.push(s);
                // The allocation of a longer array ends the run.
                out.extend((!grown.is_empty()).then(|| Stmt::Assume(grown, Vec::new())));
            }
            out.extend(self.ruled(s));
            out.extend(self.elems_after(s));
            out.extend(after);
            out.extend(self.keeps_answered(s));
            self.unshow(s);
            out.extend(self.assumed(s));
            // Past the row, which decides what holds its result's length.
            out.extend(self.ensured(s));
            out.extend(self.quantified(s));
        }
        Ok(out)
    }

    /// The quantifiers the result clause of the callee of row `s` states of a
    /// result of several parts: a call that binds one word assumes its own
    /// ([`Arrays::call`]). A quantifier over an argument the callee may write,
    /// or one the model does not read, is left out, which assumes less.
    fn quantified(&self, s: &St) -> Option<Stmt> {
        let St::Let(
            n,
            Rhs::Call {
                kind: Callee::Fn(g),
                args,
                solved,
                ..
            },
        ) = s
        else {
            return None;
        };
        let k = self.slots.call(*g, solved).filter(|_| self.whole(*n))?;
        let at = |p: Name| match p.index().checked_sub(1) {
            None => Some(n.index()),
            Some(j) => match args.get(j)? {
                (
                    Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)),
                    vyrn_frontend::ast::Capability::Read,
                ) => Some(self.root[m.index()]),
                _ => None,
            },
        };
        let c = &self.slots.calls[k];
        let held = c.post.iter();
        let held: Vec<Quant> = held
            .filter_map(|q| quant(q, self.slots, &at, &c.solved))
            .collect();
        (!held.is_empty()).then(|| Stmt::Assume(Vec::new(), held))
    }

    /// The declared result clause of the callee of row `s`, a direct call
    /// ([`Body::ensured`], or [`Contracts::states`] in a whole-body proof),
    /// with the name the call binds, its arguments and the first slot that
    /// keeps what the clause reads as `old(..)`: in a whole-body proof that
    /// states no ghost, a ghost's.
    fn stated<'s>(
        &'s self,
        s: &'s St,
    ) -> Option<(Option<Name>, &'s [Passed], &'s Ensures, Option<usize>)> {
        let (n, rhs) = match s {
            St::Let(n, rhs) => (Some(*n), rhs),
            St::Do { rhs, .. } => (None, rhs),
            _ => return None,
        };
        let Rhs::Call {
            kind: Callee::Fn(g),
            args,
            solved,
            ..
        } = rhs
        else {
            return None;
        };
        let own = (self.body.ensured.iter()).find(|e| e.id == *g && e.solved == *solved);
        if let Some(e) = own {
            return Some((n, args, &e.clause, Some(self.slots.old)));
        }
        let contracts = self.contract.as_ref()?.contracts;
        let e = contracts.states.get(&contracts.runs(rhs)?)?;
        let room = self.ghosts.known.is_empty() && e.olds().len() <= OLDS;
        Some((n, args, e, room.then_some(self.slots.ghost)))
    }

    /// The value of argument `k` of `args` as the model reads it.
    fn passed(&self, args: &[Passed], k: usize) -> Option<Val> {
        match &args.get(k)?.0 {
            Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)) => Some(self.rooted(*m)),
            Arg::Val(v) => Some(v.clone()),
            Arg::Place(_) => None,
        }
    }

    /// The sets that keep, before the call of row `s`, what its callee's
    /// result clause reads as `old(..)`.
    fn olds_kept(&self, s: &St) -> Vec<Stmt> {
        let Some((_, args, e, Some(first))) = self.stated(s) else {
            return Vec::new();
        };
        let kept = e.olds().into_iter().enumerate().map(|(j, (k, part, _))| {
            let was = self
                .passed(args, k)
                .and_then(|of| match (of, part.as_deref()) {
                    (Val::Name(m), Some(f)) if is_length(f) => self.length_of(m).ok(),
                    (Val::Name(m), Some(f)) => self.slots.field(m.index(), f).map(Ex::Var),
                    (Val::Name(m), None) => (!self.whole(m)).then(|| Ex::Var(m.index())),
                    (Val::Lit(_), _) => None,
                });
            // One the model does not read is any value.
            Stmt::Set(first + j, was.unwrap_or_else(|| any(None)))
        });
        kept.collect()
    }

    /// What the declared result clause of the callee of row `s` states after
    /// it, over the call's result and arguments and what
    /// [`Arrays::olds_kept`] set. Every return of the callee checks or proves
    /// the clause. A comparison the model does not read is left out, which
    /// assumes less.
    fn ensured(&self, s: &St) -> Vec<Stmt> {
        let Some((n, args, e, first)) = self.stated(s) else {
            return Vec::new();
        };
        let param = |k: usize| self.passed(args, k);
        let olds = e.olds();
        let old = |k: usize, part: Option<&str>| {
            let at = || (olds.iter()).position(|(m, p, _)| *m == k && p.as_deref() == part);
            let slot = first? + at()?;
            Some(Val::Name(Name(slot as u32)))
        };
        let result = n.map(|n| self.rooted(n));
        let result = result.as_ref();
        let read = |ps: Option<Vec<Poly>>| self.view_lengths(ps?).ok();
        let assume = |ps: Vec<Poly>| vec![Stmt::Assume(ps, Vec::new())];
        let mut after = Vec::new();
        for p in e.products_over(result, &param, &old).flatten() {
            after.extend(
                read(product_polys(&p, self.slots))
                    .map(assume)
                    .into_iter()
                    .flatten(),
            );
        }
        for a in e.payload_over(result, &param, &old).flatten() {
            let assume = |ps| Stmt::Assume(ps, Vec::new());
            after.extend(n.and_then(|n| self.of_variant(n, &a, assume)));
        }
        // An implication is one guarded fact, so it also serves a premise the
        // body tests later. It is left out where a premise is not read.
        for (when, then) in e.guarded_over(result, &param, &old) {
            let polys = |a: &Atom| read(atom_polys(a, self.slots));
            let when = when.iter().map(polys).collect::<Option<Vec<_>>>();
            let then: Vec<Poly> = then.iter().filter_map(polys).flatten().collect();
            if let (Some(when), false) = (when, then.is_empty()) {
                let fact = Quant::plain(then, when.concat());
                after.push(Stmt::Assume(Vec::new(), vec![fact]));
            }
        }
        // One of several cases holds, and the oracle's Boolean picks it, so
        // every run is the model's. Where one says nothing the model reads,
        // neither do they all.
        let mut cases = (0..e.cases()).map(|c| -> Vec<Poly> {
            (e.over(c, result, &param, &old).flatten())
                .filter_map(|a| read(atom_polys(&a, self.slots)))
                .flatten()
                .collect()
        });
        let mut said: Vec<Vec<Poly>> = cases.by_ref().take_while(|c| !c.is_empty()).collect();
        if said.len() == e.cases() {
            let last = said.pop().map(assume).unwrap_or_default();
            after.extend(said.into_iter().fold(last, |rest, c| {
                let pick = |x| Stmt::Ite(x, assume(c.clone()), rest.clone());
                vec![self.through_test(Some((0, 2)), pick)]
            }));
        }
        after
    }

    /// Name `n` as the model reads it: an array under the name it borrows.
    fn rooted(&self, n: Name) -> Val {
        Val::Name(Name(self.root[n.index()] as u32))
    }

    /// Atom `a` over what a variant of the sum name `n` holds, as `state` puts
    /// it, where `n` is that variant; `None` where the model does not read it.
    fn of_variant(&self, n: Name, a: &Atom, state: impl FnOnce(Vec<Poly>) -> Stmt) -> Option<Stmt> {
        use vyrn_frontend::core::check::payload_of;
        let (tag, _) = self.slots.sum(n.index())?;
        let sides = || a.l.terms().chain(a.r.terms());
        let mut of = sides().filter_map(|(_, o)| payload_of(o.part.as_deref()?));
        let (c, _) = of.next()?;
        if of.any(|(d, _)| d != c) {
            return None;
        }
        let t = self.slots.variant(n.index(), c)?;
        let ps = self.view_lengths(atom_polys(a, self.slots)?).ok()?;
        let is = Ex::Op(Calc::Eq, vec![Ex::Var(tag), Ex::Lit(t as i128)]);
        Some(self.by_test(is, vec![state(ps)], Vec::new()))
    }

    /// The elements of array literal `vs` that array name `x` takes, each a
    /// name or a literal in `Int64`, whose push the logic shows fits; `None`
    /// for an array of other elements or a literal past `LITERAL` of them.
    fn elements(&self, x: usize, vs: &[Val]) -> Option<Vec<Ex>> {
        let Kind::Array { elem } = self.slots.kind(x) else {
            return None;
        };
        bounds(elem)?;
        (vs.len() <= LITERAL).then_some(())?;
        let w = self.slots.elem_window(x);
        let int64 = -(MAX + 1)..=MAX;
        vs.iter()
            .map(|v| match val(v, self.slots, w).ok()? {
                Ex::Lit(c) if !int64.contains(&c) => None,
                e @ (Ex::Lit(_) | Ex::Var(_)) => Some(e),
                _ => None,
            })
            .collect()
    }

    /// What the clause of builtin `callee` states of the length of the
    /// array its call hands `n`, which holds that length
    /// ([`Arrays::views`]): what its shape map says ([`prelude::shape_map`]),
    /// or its receiver's, shifted within the clause's bounds
    /// ([`prelude::resizes`]). `None` where the clause has a case for only
    /// some receivers, or the model reads no operand's length.
    fn resized(&self, n: Name, callee: &str, args: &[Passed]) -> Option<Stmt> {
        self.view(n)?;
        let len = |k: usize| match &args.get(k)?.0 {
            Arg::Val(Val::Lit(Lit::Str(text))) => Some(Poly::constant(text.len() as i128)),
            Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)) => {
                crate::vcgen::ex_poly(&self.length_of(*m).ok()?)
            }
            _ => None,
        };
        let (base, lo, hi) = match prelude::shape_map(callee, args) {
            ShapeMap::Copies(k) => (len(k)?, &0, &Some(0)),
            ShapeMap::Appends(k) => (len(0)?.plus(&len(k)?, 1), &0, &Some(0)),
            ShapeMap::Empties => (Poly::constant(0), &0, &Some(0)),
            _ => match prelude::resizes(callee, args)? {
                [((None, None), (lo, hi))] => (len(0)?, lo, hi),
                _ => return None,
            },
        };
        let shift = Poly::var(n.index(), 1).plus(&base, -1);
        let mut polys = vec![shift.clone().shift(-i128::from(*lo))];
        polys.extend(hi.map(|hi| shift.scale(-1).shift(i128::from(hi))));
        Some(Stmt::Assume(polys, Vec::new()))
    }

    /// That length `len` is `k` past the `k` pushes of a literal, which a
    /// search would find by reading each.
    fn filled(&self, len: usize, k: usize) -> Option<Stmt> {
        let over = Poly::var(len, 1).shift(-(k as i128));
        (self.contract.is_some() && k > 1)
            .then(|| Stmt::Assume(vec![over.scale(-1), over], Vec::new()))
    }

    /// The length array name `place` takes with array `value`, where a slot
    /// holds the value's length.
    fn stored_length(&self, place: &Place, value: &Val) -> Option<Stmt> {
        let (Place::Name(n), Val::Name(m)) = (place, value) else {
            return None;
        };
        let from = self.length_of(*m).ok()?;
        let a = self.root[n.index()];
        let to = (self.slots.list(n.index()) && a != self.root[m.index()]).then(|| len_at(a))??;
        let past = Poly::var(to, 1).plus(&crate::vcgen::ex_poly(&from)?, -1);
        Some(Stmt::Assume(vec![past.scale(-1), past], Vec::new()))
    }

    /// Row `s`, which the model does not read, as what it may write: a
    /// `let` or a `do` of a right-hand side that writes no other name
    /// ([`pure`]) sets its name to any value ([`Arrays::havoc`]), and a
    /// store into a value no slot holds sets nothing. `None` for any other
    /// row, which leaves the body outside the model: a check above all,
    /// since a proof that covered one the model cannot state would remove
    /// it with nothing shown.
    fn unread(&mut self, s: &St) -> Option<Stmt> {
        match s {
            St::Let(n, rhs @ Rhs::Call { callee, args, .. }) if pure(rhs) => {
                let havoc = self.havoc(*n, true)?;
                let len = self.resized(*n, callee, args);
                Some(Stmt::Block(std::iter::once(havoc).chain(len).collect()))
            }
            St::Let(n, rhs) if pure(rhs) => self.havoc(*n, true),
            St::Do { rhs, .. } if pure(rhs) => Some(Stmt::Block(Vec::new())),
            // A check a build runs, where the model assumes such checks
            // ([`removed`]), is an assumption it may drop: a run past it goes
            // on either way. Any other check stays a goal, so one the model
            // cannot state leaves the body outside: a proof that covered it
            // would remove a check nothing showed.
            // A proof row is no check: the program is refused where the prover
            // leaves one open, so none is removed with it.
            St::Check(c) if self.kept && (c.runs() || !c.rule.runs()) => {
                Some(Stmt::Block(Vec::new()))
            }
            // A store of one array into a name that holds its length in
            // its own slot leaves that slot the stored array's length.
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.view(*n).is_some() && !self.unheld(&Place::Name(*n)) => {
                match self.bounded(*m) {
                    Ok(len) => Some(Stmt::Set(n.index(), len)),
                    Err(_) => self.store_any(&Place::Name(*n)),
                }
            }
            St::Store { place, value, .. } => {
                let mut out = vec![self.store_any(place)?];
                out.extend(self.stored_length(place, value));
                Some(Stmt::Block(out))
            }
            // A take leaves a hole, which the kernel lets no row read before
            // a store fills it, so what its slots say stands for nothing. The
            // list it takes from a field is as long as the field's slot says.
            St::Let(n, Rhs::Take(p)) => {
                let mut out = vec![self.havoc(*n, true)?];
                if let (Place::Field(q, f), Some(_)) = (p, self.view(*n)) {
                    let len = self.field_list(q, f).map(|(x, _)| Ex::Var(x));
                    out.extend(len.map(|len| Stmt::Set(n.index(), len)));
                }
                Some(Stmt::Block(out))
            }
            // A call writes any value into each place it modifies.
            St::Let(n, rhs @ Rhs::Call { callee, args, .. }) => {
                let mut out = self.modified_any(rhs, args)?;
                out.push(self.havoc(*n, true)?);
                out.extend(self.resized(*n, callee, args));
                Some(Stmt::Block(out))
            }
            St::Do {
                rhs: rhs @ Rhs::Call { args, .. },
                ..
            } => Some(Stmt::Block(self.modified_any(rhs, args)?)),
            _ => None,
        }
    }

    /// Whether no slot holds anything of place `p`: module state, an opaque
    /// name, a field no slot holds ([`Arrays::no_slot`]), an element of an
    /// array whose elements no slot holds (a view's, a field's), and any part
    /// of such a place.
    pub(super) fn unheld(&self, p: &Place) -> bool {
        match p {
            Place::Global(_) => true,
            Place::Name(n) => matches!(self.slots.kind(n.index()), Kind::Opaque),
            Place::Elem(q, _) => {
                self.unheld(q)
                    || match &**q {
                        Place::Name(a) if self.view(*a).is_some() => true,
                        Place::Name(a) => match self.slots.kind(a.index()) {
                            Kind::Array { elem } => bounds(elem).is_none(),
                            _ => false,
                        },
                        // A field's array is its length alone.
                        Place::Field(r, f) => self.field_list(r, f).is_some(),
                        _ => false,
                    }
            }
            Place::Field(q, f) => self.unheld(q) || self.no_slot(q, f),
            Place::Key(q, _) => self.unheld(q),
        }
    }

    /// Whether field `f` of the record `p` names is of a type whose slot no
    /// row reads ([`part_window`]), a map or a float.
    fn no_slot(&self, p: &Place, f: &str) -> bool {
        let Some((r, prefix)) = path(p) else {
            return false;
        };
        let name = format!("{prefix}{f}");
        (self.slots.fields(r.index()))
            .any(|(_, g)| g.name == name && part_window(&g.ty, MAX).is_none())
    }

    /// Each place of `args` the call `rhs` modifies set to any value, but the
    /// lengths its callee leaves alone ([`Keep::Fields`]).
    fn modified_any(&mut self, rhs: &Rhs, args: &[Passed]) -> Option<Vec<Stmt>> {
        let modified = args
            .iter()
            .filter(|(_, c)| *c == vyrn_frontend::ast::Capability::Modify);
        let places: Vec<Place> = modified
            .map(|(a, _)| match a {
                Arg::Val(Val::Name(n)) => Some(Place::Name(*n)),
                Arg::Place(p) => Some(p.clone()),
                Arg::Val(Val::Lit(_)) => None,
            })
            .collect::<Option<_>>()?;
        let mut out: Vec<Stmt> = (places.iter())
            .map(|p| self.store_any(p))
            .collect::<Option<_>>()?;
        let kept: Vec<usize> = (self.kept(rhs).iter())
            .filter_map(|k| {
                let Keep::Fields(k, of) = *k else { return None };
                let p = match &args.get(k)?.0 {
                    Arg::Val(Val::Name(n)) => Place::Name(*n),
                    Arg::Place(p) => p.clone(),
                    Arg::Val(Val::Lit(_)) => return None,
                };
                let (n, part) = path(&p)?;
                let (ty, types) = (self.place_type(&p)?, self.contract?.types);
                field_lengths(self.slots, types, &ty, n.index(), &part, of)
            })
            .flatten()
            .collect();
        if !kept.is_empty() {
            leave(&mut out, &kept);
        }
        Some(out)
    }

    /// Place `place` set to any value of its type: a name's slots each so
    /// ([`Arrays::havoc`]), a field's, and each word an array holds of an
    /// element. `None` where the model cannot say so.
    fn store_any(&mut self, place: &Place) -> Option<Stmt> {
        if self.unheld(place) {
            return Some(Stmt::Block(Vec::new()));
        }
        match place {
            Place::Name(n) if self.slots.list(n.index()) && self.view(*n).is_some() => {
                self.havoc(*n, false)
            }
            // Any elements, any number of them.
            Place::Name(n) if self.slots.list(n.index()) => {
                self.contract?;
                let a = self.root[n.index()];
                let mut polys = same_lengths(self.slots, a).ok()?;
                let len = Poly::var(len_at(a)?, 1);
                polys.extend([len.scale(-1).shift(LENGTHS), len]);
                let lists = self.slots.lists(a).into_iter();
                let mut out: Vec<Stmt> = lists.map(|(l, _)| Stmt::Forget(l)).collect();
                out.push(Stmt::Assume(polys, Vec::new()));
                Some(Stmt::Block(out))
            }
            Place::Name(n) => self.havoc(*n, false),
            Place::Field(p, f) => {
                let (r, prefix) = path(p)?;
                let name = format!("{prefix}{f}");
                let inner = format!("{name}.");
                let parts: Vec<(usize, Type)> = (self.slots.fields(r.index()))
                    .filter(|(_, g)| g.name == name || g.name.starts_with(&inner))
                    .map(|(x, g)| (x, g.ty.clone()))
                    .collect();
                if parts.is_empty() {
                    return None;
                }
                let sets = parts.into_iter().filter_map(|(x, ty)| {
                    part_window(&ty, MAX).map(|w| Stmt::Set(x, any(Some(w))))
                });
                Some(Stmt::Block(sets.collect()))
            }
            Place::Elem(q, i) => {
                let Place::Name(n) = &**q else { return None };
                if self.view(*n).is_some() {
                    return Some(Stmt::Block(Vec::new()));
                }
                if bounds(self.body.names[n.index()].ty.array_of()?).is_some() {
                    return None;
                }
                // Each array holds a word of the element: a field of it, or
                // its length.
                let (i, test) = (self.val(i).ok()?, self.slots.test);
                let lists = self.slots.lists(self.root[n.index()]).into_iter();
                let stores = lists.flat_map(|(a, f)| {
                    let w = match (f, self.slots.kind(n.index())) {
                        (Some(f), _) => part_window(&f.ty, MAX),
                        (None, Kind::Nested { .. }) => Some((0, MAX + 1)),
                        (None, _) => None,
                    };
                    let store = Stmt::Store(a, i.clone(), Ex::Var(test));
                    [Stmt::Set(test, any(w)), store]
                });
                Some(Stmt::Block(stores.collect()))
            }
            _ => None,
        }
    }

    /// Local `x` set to the length `len`, at most [`LENGTHS`].
    fn length(&self, x: usize, len: Ex) -> Stmt {
        let set = Stmt::Set(x, len);
        if !self.kept {
            return set;
        }
        let room = Poly::var(x, -1).shift(LENGTHS);
        Stmt::Block(vec![set, Stmt::Assume(vec![room], Vec::new())])
    }

    /// Name `n` set to any value of its type: a word to any value of its
    /// window, a record's or a sum's slots each so, and an array, where
    /// `fresh` says this row binds it first, to a name that holds any
    /// length and elements no slot holds ([`Arrays::views`]).
    pub(super) fn havoc(&mut self, n: Name, fresh: bool) -> Option<Stmt> {
        let most = if self.kept { LENGTHS } else { MAX };
        let length = Some((0, most + 1));
        let x = n.index();
        Some(match self.slots.kind(x) {
            Kind::Opaque => Stmt::Block(Vec::new()),
            Kind::Scalar => Stmt::Set(x, any(self.slots.bounds[x])),
            Kind::Record { first, fields } => Stmt::Block(
                (fields.iter().enumerate())
                    .filter_map(|(i, f)| {
                        let w = part_window(&f.ty, most);
                        w.map(|w| Stmt::Set(first + i, any(Some(w))))
                    })
                    .collect(),
            ),
            Kind::Sum { tag, variants } => {
                let mut sets = vec![Stmt::Set(*tag, any(Some((0, variants.len() as i128))))];
                for v in variants.iter() {
                    for (j, p) in v.held.iter().enumerate() {
                        let w = part_window(p, most);
                        sets.extend(w.map(|w| Stmt::Set(tag + v.past + j, any(Some(w)))));
                    }
                }
                Stmt::Block(sets)
            }
            Kind::Array { .. } | Kind::Records { .. } | Kind::Nested { .. } => {
                // A name another row binds too may be read as an array there.
                if !fresh && self.view(n).is_none() || !self.once[x] {
                    return None;
                }
                self.views[x] = Some(self.havoc_elem(x)?);
                Stmt::Set(x, any(length))
            }
        })
    }

    /// The type of the elements of array name `n`, a string's bytes.
    pub(super) fn havoc_elem(&self, n: usize) -> Option<Type> {
        let ty = &self.body.names[n].ty;
        match self.slots.kind(n) {
            _ if ty.is_string() => Some(BYTE.clone()),
            // A named type's elements are its base's.
            Kind::Array { elem } if ty.array_of().is_none() => Some(elem.clone()),
            _ => ty.array_of().cloned(),
        }
    }

    /// [`Arrays::known`] after `s`.
    fn track(&mut self, s: &Stmt) {
        fn reads(e: &Ex, x: usize) -> bool {
            match e {
                Ex::Var(y) => *y == x,
                Ex::Op(_, a) => a.iter().any(|e| reads(e, x)),
                _ => false,
            }
        }
        // A local, or a comparison of locals and literals.
        let plain = |e: &Ex| {
            let leaf = |e: &Ex| matches!(e, Ex::Var(y) if *y < WIDE) || matches!(e, Ex::Lit(_));
            match e {
                Ex::Var(y) => *y < WIDE,
                Ex::Op(Calc::Lt | Calc::Le, a) => a.iter().all(leaf),
                _ => false,
            }
        };
        match s {
            Stmt::Set(x, e) => {
                self.known.retain(|(a, f)| a != x && !reads(f, *x));
                if plain(e) && !reads(e, *x) {
                    self.known.push((*x, e.clone()));
                }
            }
            Stmt::Block(ss) => ss.iter().for_each(|s| self.track(s)),
            Stmt::Ite(..) | Stmt::Loop { .. } => self.known.clear(),
            _ => {}
        }
    }

    /// The local `x` copies, through [`Arrays::known`], for an element read
    /// or a branch at `x`.
    pub(super) fn index(&self, i: Ex) -> Ex {
        match i {
            Ex::Var(x) => match self.known.iter().find(|(a, _)| *a == x) {
                Some((_, Ex::Var(y))) => Ex::Var(*y),
                _ => Ex::Var(x),
            },
            i => i,
        }
    }

    /// The value a set stores: the comparison a copied local holds, through
    /// [`Arrays::known`], or `e`.
    fn settle(&self, e: Ex) -> Ex {
        match e {
            Ex::Var(y) => match self.known.iter().find(|(a, _)| *a == y) {
                Some((_, c @ Ex::Op(..))) => c.clone(),
                _ => Ex::Var(y),
            },
            e => e,
        }
    }

    /// The rows `ss` of a branch or a loop body, which start from `known`.
    fn nested(&mut self, ss: &[St], known: Vec<(usize, Ex)>) -> Result<Vec<Stmt>, Unfit> {
        self.known = known;
        self.rows(ss)
    }

    /// Takes the arrays an arm made, those of [`Arrays::sized`] past `from`,
    /// and keeps in `every` those each arm so far made. A run that takes
    /// another arm never makes an array only this one does, so its length
    /// is bounded past the arms only where every arm bounds it.
    fn arm_sized(&mut self, from: usize, every: &mut Option<Vec<usize>>) {
        let own = self.sized.split_off(from);
        match every {
            Some(all) => all.retain(|a| own.contains(a)),
            None => *every = Some(own),
        }
    }

    /// The set of local `n` to `v`: a `Bool` literal as the comparison of
    /// literals that `wp` splits on, which holds the same value.
    fn set(&self, n: usize, v: &Val) -> Result<Stmt, Unfit> {
        let e = match v {
            Val::Lit(Lit::Bool(b)) => {
                let op = if *b { Calc::Le } else { Calc::Lt };
                Ex::Op(op, vec![Ex::Lit(0), Ex::Lit(0)])
            }
            v => self.settle(self.val_at(v, n)?),
        };
        Ok(Stmt::Set(n, e))
    }

    fn row(&mut self, s: &St) -> Result<Option<Stmt>, Unfit> {
        Ok(Some(match s {
            // An array another array is stored into is its length alone,
            // which its name's slot holds.
            St::Let(n, rhs) if self.reassigned[n.index()] => {
                let len = match rhs {
                    Rhs::Read(Place::Name(m))
                    | Rhs::Take(Place::Name(m))
                    | Rhs::Val(Val::Name(m)) => self.bounded(*m)?,
                    Rhs::Make(Ctor::Array, vs) => Ex::Lit(vs.len() as i128),
                    Rhs::Val(Val::Lit(Lit::Str(text))) => Ex::Lit(text.len() as i128),
                    // A copy is as long as what it copies.
                    Rhs::Call { callee, args, .. } if copies(callee) => match args.first() {
                        Some((Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)) => {
                            self.length_of(*m)?
                        }
                        _ => return Err("a copy of a place other than a name"),
                    },
                    rhs if pure(rhs) => {
                        let call = Ex::Call(OPAQUE, Vec::new(), Vec::new());
                        Ex::Fit(0, MAX as u128 + 1, Box::new(call))
                    }
                    _ => return Err("an array of no length the model reads"),
                };
                Stmt::Set(n.index(), len)
            }
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.reassigned[n.index()] => Stmt::Set(n.index(), self.bounded(*m)?),
            St::Store {
                place: Place::Name(n),
                value: Val::Lit(Lit::Str(text)),
                ..
            } if self.reassigned[n.index()] => Stmt::Set(n.index(), Ex::Lit(text.len() as i128)),
            // A borrow of an element of an array of arrays keeps its index.
            St::Let(n, Rhs::Read(Place::Elem(p, i)))
                if self.slots.list(n.index()) && self.nested_of(p).is_some() =>
            {
                let a = self.nested_of(p).ok_or("matched above")?;
                self.views[n.index()] = self.slots.nested(a).cloned();
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(a, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)))
                if self.view(*m).is_some() =>
            {
                self.views[n.index()] = self.view(*m).cloned();
                Stmt::Set(n.index(), Ex::Var(m.index()))
            }
            // A borrow of a record's field, a string or an array of words.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if self.slots.list(n.index()) && self.field_list(p, f).is_some() =>
            {
                let (x, t) = self.field_list(p, f).ok_or("matched above")?;
                self.views[n.index()] = Some(t.clone());
                Stmt::Set(n.index(), Ex::Var(x))
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if copies(callee)
                    && matches!(&args[..], [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)] if self.view(*m).is_some()) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _)] = &args[..] else {
                    return Err("matched above");
                };
                self.views[n.index()] = self.view(*m).cloned();
                Stmt::Set(n.index(), Ex::Var(m.index()))
            }
            // The length of an array whose type states it.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if is_length(f) && self.stated_length(p).is_some() =>
            {
                let len = self.stated_length(p).ok_or("matched above")?;
                Stmt::Set(n.index(), Ex::Lit(len as i128))
            }
            // An inner array's length; any value of its elements' type.
            St::Let(n, Rhs::Read(Place::Field(p, f)))
                if is_length(f) && self.inner_len(p).is_some() =>
            {
                let len = self.inner_len(p).ok_or("matched above")?;
                self.length(n.index(), len)
            }
            St::Let(n, Rhs::Read(Place::Elem(p, _))) if self.inner_elem(p).is_some() => {
                let any = Ex::Call(OPAQUE, Vec::new(), Vec::new());
                match self.inner_elem(p).and_then(bounds) {
                    Some((lo, hi)) => {
                        Stmt::Set(n.index(), Ex::Fit(lo, (hi - lo) as u128, Box::new(any)))
                    }
                    // An element no word holds: any value, which the model
                    // reads nowhere.
                    None if matches!(self.slots.kind(n.index()), Kind::Opaque) => {
                        Stmt::Set(n.index(), any)
                    }
                    None => return Err("an inner element of a type other than a word"),
                }
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m))) if self.whole(*n) => {
                self.copy(n.index(), *m)
            }
            St::Let(
                n,
                Rhs::Call {
                    kind: Callee::Ctor,
                    callee,
                    args,
                    ..
                },
            ) if self.whole(*n) => {
                let (tag, variants) = self.slots.sum(n.index()).ok_or("a variant of a record")?;
                let word = callee.rsplit('.').next().unwrap_or(callee);
                let (t, v) = (variants.iter().enumerate())
                    .find(|(_, v)| v.name == word)
                    .ok_or("a variant its sum does not declare")?;
                let (first, count) = (tag + v.past, v.held.len());
                let mut sets = vec![Stmt::Set(tag, Ex::Lit(t as i128))];
                if args.len() != count {
                    return Err("a variant with other than its payloads");
                }
                let lists: Vec<bool> = v.held.iter().map(|p| inner_elem(p).is_some()).collect();
                for (j, (a, _)) in args.iter().enumerate() {
                    let v = match a {
                        Arg::Val(Val::Name(x)) | Arg::Place(Place::Name(x)) if lists[j] => {
                            self.length_of(*x)?
                        }
                        Arg::Val(v) => self.val_at(v, first + j)?,
                        Arg::Place(Place::Name(x)) => self.val(&Val::Name(*x))?,
                        Arg::Place(_) => return Err("a payload of a part"),
                    };
                    sets.push(Stmt::Set(first + j, v));
                }
                Stmt::Block(sets)
            }
            St::Let(n, Rhs::Make(Ctor::Record(_, fs), vs)) if self.whole(*n) => {
                let mut sets = Vec::with_capacity(fs.len());
                for (x, f) in self.slots.fields(n.index()) {
                    // A field of a record in the record takes the same field
                    // of the record the literal names.
                    if let Some((head, rest)) = f.name.split_once('.') {
                        let at = (fs.iter().position(|g| *g == head))
                            .ok_or("a record literal that fills no field")?;
                        let Val::Name(m) = &vs[at] else {
                            return Err("a record in a record other than a name's");
                        };
                        let y = (self.slots.field(m.index(), rest))
                            .ok_or("a record of a type other than its field's")?;
                        sets.push(Stmt::Set(x, Ex::Var(y)));
                        continue;
                    }
                    let at = (fs.iter().position(|g| *g == f.name))
                        .ok_or("a record literal that fills no field")?;
                    let v = match (&vs[at], bounds(&f.ty), inner_elem(&f.ty)) {
                        // A field the model holds nothing of takes nothing;
                        // an array field of any element holds its length.
                        (_, None, None) if f.ty.array_of().is_none() => continue,
                        (Val::Name(m), None, _) => self.length_of(*m)?,
                        (Val::Lit(Lit::Str(text)), None, _) => Ex::Lit(text.len() as i128),
                        (v, _, _) => self.val_at(v, x)?,
                    };
                    sets.push(Stmt::Set(x, v));
                }
                Stmt::Block(sets)
            }
            // A popped value no row reads leaves only the pop.
            St::Let(n, Rhs::Call { callee, args, .. })
                if pops(callee) && self.unread.contains(&n.index()) =>
            {
                match &args[..] {
                    [(Arg::Place(p), _)] => self.pop(p)?,
                    [(Arg::Val(Val::Name(m)), _)] => self.pop(&Place::Name(*m))?,
                    _ => return Err("a pop other than of a name"),
                }
            }
            // `pop` answers the `Some` of the last element, which it drops,
            // or `None` from an empty array.
            St::Let(n, Rhs::Call { callee, args, .. }) if self.whole(*n) && pops(callee) => {
                let a = match &args[..] {
                    [(Arg::Place(p), _)] => self.of(p)?,
                    [(Arg::Val(Val::Name(m)), _)] => self.of(&Place::Name(*m))?,
                    _ => return Err("a pop other than of a name"),
                };
                // The builtin answers a sum of two variants: one with the
                // element, one with nothing.
                if !self.slots.array(a) {
                    return Err("a pop of a record or an array");
                }
                let (tag, variants) = self.slots.sum(n.index()).ok_or("a pop into a record")?;
                let at = |k: usize| variants.iter().position(|v| v.held.len() == k);
                let (Some(some), Some(none), 2) = (at(1), at(0), variants.len()) else {
                    return Err("a pop into a sum other than an option");
                };
                let payload = tag + variants[some].past;
                let test = self.slots.test;
                let last = Ex::Op(Calc::Sub, vec![Ex::Len(a), Ex::Lit(1)]);
                let full = vec![
                    Stmt::Set(tag, Ex::Lit(some as i128)),
                    Stmt::Set(payload, Ex::Get(a, Box::new(last))),
                    Stmt::Pop(a),
                ];
                let empty = vec![Stmt::Set(tag, Ex::Lit(none as i128))];
                let nonempty = Ex::Op(Calc::Lt, vec![Ex::Lit(0), Ex::Len(a)]);
                Stmt::Block(vec![
                    Stmt::Set(test, nonempty),
                    Stmt::Ite(Ex::Var(test), full, empty),
                ])
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.displaces(callee, args).is_some() =>
            {
                let (p, i, v) = self.displaces(callee, args).ok_or("matched above")?;
                self.displaced(*n, &p, i, v)?
            }
            // A record in a record, read whole.
            St::Let(n, Rhs::Read(Place::Field(p, f))) if self.slots.record(n.index()) => {
                let sets = self.sub_fields(p, f, *n)?.into_iter();
                Stmt::Block(sets.map(|(x, y)| Stmt::Set(x, Ex::Var(y))).collect())
            }
            St::Let(n, Rhs::Read(Place::Elem(p, i))) if self.whole(*n) => {
                let i = self.index(self.val(i)?);
                let sets = self.by_field(p, *n)?.into_iter();
                Stmt::Block(
                    sets.map(|(l, x)| Stmt::Set(x, Ex::Get(l, Box::new(i.clone()))))
                        .collect(),
                )
            }
            St::Let(n, _) if self.whole(*n) => {
                return Err("a record or a sum other than a name's, a literal or a variant")
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if matches!(&**p, Place::Elem(..)) => {
                let Place::Elem(p, i) = &**p else {
                    unreachable!("matched above")
                };
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(self.list_of(p, f)?, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if !matches!(&**p, Place::Name(m) if self.slots.list(m.index())) => {
                Stmt::Set(n.index(), Ex::Var(self.field(p, f)?))
            }
            St::Let(n, Rhs::Read(Place::Name(m)) | Rhs::Val(Val::Name(m)))
                if self.slots.list(n.index()) =>
            {
                self.root[n.index()] = self.root[m.index()];
                return Ok(None);
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if holds(callee)
                    && self.slots.list(n.index())
                    && matches!(args.first(), Some((Arg::Val(Val::Name(m)), _)) if self.view(*m).is_none()) =>
            {
                let Some((Arg::Val(Val::Name(m)), _)) = args.first() else {
                    unreachable!("matched above")
                };
                self.root[n.index()] = self.root[m.index()];
                return Ok(None);
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.slots.records(n.index()) && pushes(callee) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                let (Arg::Val(Val::Name(r)) | Arg::Place(Place::Name(r))) = v else {
                    return Err("a push of a record other than a name's");
                };
                let pushes = self.by_field(&Place::Name(*m), *r)?.into_iter();
                self.root[n.index()] = self.root[m.index()];
                Stmt::Block(pushes.map(|(l, x)| Stmt::Push(l, Ex::Var(x))).collect())
            }
            St::Let(n, Rhs::Call { callee, args, .. })
                if self.slots.nested(n.index()).is_some() && pushes(callee) =>
            {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                let (Arg::Val(Val::Name(v)) | Arg::Place(Place::Name(v))) = v else {
                    return Err("a push of an array other than a name's");
                };
                if self.view(*m).is_some() {
                    return Err("a push onto an array whose elements no slot holds");
                }
                let len = self.length_of(*v)?;
                self.root[n.index()] = self.root[m.index()];
                Stmt::Push(self.root[m.index()], len)
            }
            St::Let(n, Rhs::Call { callee, args, .. }) if self.array(*n) && pushes(callee) => {
                let [(Arg::Val(Val::Name(m)) | Arg::Place(Place::Name(m)), _), (v, _)] = &args[..]
                else {
                    return Err("a push other than onto a name");
                };
                if self.view(*m).is_some() {
                    return Err("a push onto an array whose elements no slot holds");
                }
                let w = self.slots.elem_window(m.index());
                let v = match v {
                    Arg::Val(v) => val(v, self.slots, w),
                    Arg::Place(Place::Name(x)) => Ok(Ex::Var(x.index())),
                    Arg::Place(_) => Err("a push of a part"),
                };
                let a = self.root[m.index()];
                self.root[n.index()] = a;
                match v {
                    Ok(v) => Stmt::Push(a, v),
                    // A value the model does not read is any element.
                    Err(_) => {
                        let elem = match self.slots.kind(m.index()) {
                            Kind::Array { elem } => bounds(elem),
                            _ => None,
                        };
                        self.through_test(elem, |e| Stmt::Push(a, e))
                    }
                }
            }
            // An empty array no loop encloses is the array's first value: its
            // slot is read nowhere before, so the runs of the model that
            // keep it empty are the program's.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.slots.list(n.index()) && vs.is_empty() && self.depth == 0 =>
            {
                let mut polys = Vec::new();
                for (a, _) in self.slots.lists(n.index()) {
                    let len = len_at(a).ok_or("an array past a clause's atoms")?;
                    polys.extend([Poly::var(len, -1), Poly::var(len, 1)]);
                }
                self.sized.push(n.index());
                Stmt::Assume(polys, Vec::new())
            }
            // An array literal of words no loop encloses is its elements,
            // pushed onto an empty array.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.depth == 0 && self.elements(n.index(), vs).is_some() =>
            {
                let len = len_at(n.index()).ok_or("an array past a clause's atoms")?;
                let empty = Stmt::Assume(vec![Poly::var(len, -1), Poly::var(len, 1)], Vec::new());
                let elems = self.elements(n.index(), vs).ok_or("matched above")?;
                let pushes = elems.into_iter().map(|e| Stmt::Push(n.index(), e));
                self.sized.push(n.index());
                let filled = self.filled(len, vs.len());
                Stmt::Block(std::iter::once(empty).chain(pushes).chain(filled).collect())
            }
            // Any other array literal no loop encloses holds as many
            // elements as it lists, each any value: its slots are read
            // nowhere before, so the runs that give them the literal's
            // elements are the program's.
            St::Let(n, Rhs::Make(Ctor::Array, vs))
                if self.slots.list(n.index()) && self.depth == 0 =>
            {
                let mut polys = Vec::new();
                let k = vs.len() as i128;
                for (a, _) in self.slots.lists(n.index()) {
                    let len = len_at(a).ok_or("an array past a clause's atoms")?;
                    polys.extend([Poly::var(len, -1).shift(k), Poly::var(len, 1).shift(-k)]);
                }
                self.sized.push(n.index());
                Stmt::Assume(polys, Vec::new())
            }
            // A string literal no loop encloses is its bytes, pushed onto
            // an empty array.
            St::Let(n, Rhs::Val(Val::Lit(Lit::Str(text))))
                if self.slots.array(n.index()) && self.depth == 0 && text.len() <= LITERAL =>
            {
                let len = len_at(n.index()).ok_or("an array past a clause's atoms")?;
                let empty = Stmt::Assume(vec![Poly::var(len, -1), Poly::var(len, 1)], Vec::new());
                let bytes = text
                    .bytes()
                    .map(|b| Stmt::Push(n.index(), Ex::Lit(b.into())));
                self.sized.push(n.index());
                let filled = self.filled(len, text.len());
                Stmt::Block(std::iter::once(empty).chain(bytes).chain(filled).collect())
            }
            St::Let(n, _) if self.slots.list(n.index()) => {
                return Err("an array other than a name's")
            }
            St::Let(n, Rhs::Read(Place::Elem(p, i))) => {
                let i = self.index(self.val(i)?);
                Stmt::Set(n.index(), Ex::Get(self.of(p)?, Box::new(i)))
            }
            St::Let(n, Rhs::Read(Place::Field(p, f))) if is_length(f) => {
                self.length(n.index(), Ex::Len(self.of(p)?))
            }
            St::Let(n, Rhs::Val(v)) => self.set(n.index(), v)?,
            St::Let(
                n,
                Rhs::Call {
                    kind: Callee::Fn(g),
                    args,
                    solved,
                    ..
                },
            ) if self.slots.call(*g, solved).is_some() => self.call(n.index(), *g, solved, args)?,
            St::Let(n, rhs) if self.masked(*n, rhs).is_some() => {
                self.masked(*n, rhs).ok_or("matched above")?
            }
            St::Let(n, rhs) => {
                let e = ex(rhs, self.slots, self.slots.window(n.index()))?;
                // Where the model shows the removed rows alone, an operation
                // may wrap as the wasm does: no goal asks that it fits.
                let width = self.slots.window(n.index());
                if self.mode == Mode::WrapsAll || self.mode == Mode::Wraps && width.is_none() {
                    let width = width.unwrap_or(INT64);
                    if let Some(s) = self.wrapping(n.index(), &e, width) {
                        return Ok(Some(s));
                    }
                }
                // An operation or a conversion wraps at its result's width.
                // `Int64`'s operations wrap in the slot already; a
                // conversion to it wraps a `UInt64` past it.
                let conv = matches!(rhs, Rhs::Prim(Op::Conv(_), ..));
                // A proof of what the body shows its callers reads a write
                // that may wrap as any value ([`only_obligations`]). This one
                // never does: it is the value it converts, in that one's
                // window, which an element's slot states nowhere else.
                if let (true, Some(m)) = (self.kept, widened(self.body, *n, rhs)) {
                    let (x, y) = (Poly::var(n.index(), 1), Poly::var(m.index(), 1));
                    return Ok(Some(Stmt::Block(vec![
                        Stmt::Set(n.index(), any(self.slots.bounds[m.index()])),
                        Stmt::Assume(vec![x.plus(&y, -1), y.plus(&x, -1)], Vec::new()),
                    ])));
                }
                if conv && self.mode == Mode::WrapsAll {
                    let (lo, m) = width.unwrap_or(INT64);
                    let hi = lo + m as i128 - 1;
                    let within = [(Ex::Lit(lo), e.clone()), (e.clone(), Ex::Lit(hi))];
                    let set = self.exact_where(n.index(), &e, &within, (lo, hi));
                    return Ok(Some(Stmt::Block(set)));
                }
                let wraps =
                    conv || matches!(e, Ex::Op(Calc::Add | Calc::Sub | Calc::Mul | Calc::Neg, _));
                Stmt::Set(
                    n.index(),
                    match (self.slots.window(n.index()), conv) {
                        (Some((lo, m)), _) if wraps => Ex::Fit(lo, m, Box::new(e)),
                        (None, true) => Ex::Fit(INT64.0, INT64.1, Box::new(e)),
                        _ => e,
                    },
                )
            }
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.whole(*n) => self.copy(n.index(), *m),
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } if matches!(&**p, Place::Elem(..)) => {
                let Place::Elem(p, i) = &**p else {
                    unreachable!("matched above")
                };
                let l = self.list_of(p, f)?;
                let lists = self.slots.lists(self.of(p)?);
                let w = (lists.iter()).find_map(|(m, g)| window(&g.filter(|_| *m == l)?.ty));
                Stmt::Store(l, self.val(i)?, val(value, self.slots, w)?)
            }
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } if matches!(value, Val::Name(m) if self.slots.record(m.index())) => {
                let Val::Name(m) = value else {
                    return Err("matched above");
                };
                let sets = self.sub_fields(p, f, *m)?.into_iter();
                Stmt::Block(sets.map(|(y, x)| Stmt::Set(x, Ex::Var(y))).collect())
            }
            St::Store {
                place: Place::Field(p, f),
                value,
                ..
            } => match (self.field_list(p, f), value) {
                (Some((x, _)), Val::Name(m)) => Stmt::Set(x, self.length_of(*m)?),
                (Some(_), _) => return Err("a field of an array set from a literal"),
                (None, _) => {
                    let x = self.field(p, f)?;
                    Stmt::Set(x, self.val_at(value, x)?)
                }
            },
            St::Store {
                place: Place::Name(n),
                value,
                ..
            } if !self.slots.list(n.index()) => self.set(n.index(), value)?,
            St::Store {
                place: Place::Name(n),
                value: Val::Name(m),
                ..
            } if self.root[n.index()] == self.root[m.index()] => return Ok(None),
            // A store into an inner array keeps its length.
            St::Store {
                place: Place::Elem(p, _),
                ..
            } if self.inner_elem(p).is_some() && matches!(&**p, Place::Elem(..)) => {
                Stmt::Block(Vec::new())
            }
            St::Store {
                place: Place::Elem(p, i),
                value: Val::Name(v),
                ..
            } if self.nested_of(p).is_some() => {
                let a = self.nested_of(p).ok_or("matched above")?;
                Stmt::Store(a, self.val(i)?, self.length_of(*v)?)
            }
            St::Store {
                place: Place::Elem(p, i),
                value: Val::Name(r),
                ..
            } if self.whole(*r) => {
                let i = self.val(i)?;
                let stores = self.by_field(p, *r)?.into_iter();
                Stmt::Block(
                    stores
                        .map(|(l, x)| Stmt::Store(l, i.clone(), Ex::Var(x)))
                        .collect(),
                )
            }
            St::Store {
                place: Place::Elem(p, i),
                value,
                ..
            } => {
                let w = match &**p {
                    Place::Name(n) => self.slots.elem_window(n.index()),
                    _ => None,
                };
                Stmt::Store(self.of(p)?, self.val(i)?, val(value, self.slots, w)?)
            }
            St::Do {
                rhs:
                    Rhs::Call {
                        kind: Callee::Fn(g),
                        args,
                        solved,
                        ..
                    },
                ..
            } if self.body.laws.iter().any(|l| l.id == *g) => {
                let body = self.body;
                let l = body
                    .laws
                    .iter()
                    .find(|l| l.id == *g)
                    .expect("matched above");
                self.law(l, args, solved)?
            }
            St::Do {
                rhs: Rhs::Call { callee, args, .. },
                ..
            } if pops(callee) => match &args[..] {
                [(Arg::Place(p), _)] => self.pop(p)?,
                [(Arg::Val(Val::Name(n)), _)] => self.pop(&Place::Name(*n))?,
                _ => return Err("a pop other than of a name"),
            },
            St::If {
                cond, then, els, ..
            } => {
                let (at, cond) = (self.known.clone(), self.index(self.val(cond)?));
                // A literal condition runs one branch.
                if let Ex::Lit(v) = cond {
                    return Ok(Some(Stmt::Block(match v != 0 {
                        true => self.nested(then, at)?,
                        false => self.nested(els, at)?,
                    })));
                }
                let (from, mut every) = (self.sized.len(), None);
                let then = self.nested(then, at.clone())?;
                self.arm_sized(from, &mut every);
                let els = self.nested(els, at)?;
                self.arm_sized(from, &mut every);
                self.sized.extend(every.unwrap_or_default());
                Stmt::Ite(cond, then, els)
            }
            St::Loop {
                body,
                invariant,
                site,
                ..
            } => {
                let (heads, elems) = Quant::split(self.heads(*site), self.slots.bound());
                let (inv, quants) = match invariant {
                    None => (Vec::new(), Vec::new()),
                    Some(inv) => {
                        let at = |n: Name| Some(self.root[n.index()]);
                        let quants = (inv.bounded.iter())
                            .map(|q| quant(q, self.slots, &at, &QuickMap::default()));
                        let polys = clause_polys(&inv.atoms, &inv.products, self.slots)
                            .ok_or("an invariant outside the fragment")?;
                        // The function's own proof shows each, so a proof of
                        // its checks may leave out one the model cannot read.
                        let quants = match self.kept {
                            true => quants.flatten().collect(),
                            false => (quants.collect::<Option<_>>())
                                .ok_or("an invariant quantifier outside the fragment")?,
                        };
                        (self.view_lengths(polys)?, quants)
                    }
                };
                // Each predicate of an array the invariant calls is its ghost.
                let mut inv = inv;
                for st in invariant.iter().flat_map(|i| &i.opaque) {
                    match self.ghost_atom(&st.atom) {
                        Ok(p) => inv.push(p),
                        Err(_) if self.kept => {}
                        Err(why) => return Err(why),
                    }
                }
                // Each bounded length stays in `0..=MAX`: a pop lowers one
                // only where it is past 0, and a push raises one only where
                // it is below `MAX`.
                for a in &self.sized {
                    let len = Poly::var(len_at(*a).ok_or("an array past a clause's atoms")?, 1);
                    inv.push(len.clone());
                    inv.push(len.scale(-1).shift(MAX));
                    inv.extend(same_lengths(self.slots, *a)?);
                }
                self.depth += 1;
                let body = self.nested(body, Vec::new());
                self.depth -= 1;
                Stmt::Loop {
                    inv,
                    quants,
                    body: body?,
                    line: invariant.as_ref().map(|i| i.line),
                    heads,
                    elems,
                }
            }
            St::Block { body, .. } => Stmt::Block(self.rows(body)?),
            St::Break { .. } => Stmt::Brk,
            St::Continue { .. } => Stmt::Cont,
            St::Return {
                value: Some(Val::Name(o)),
                is_try: false,
                ..
            } if self.whole(*o) => {
                let Stmt::Block(mut sets) = self.copy(self.slots.r, *o) else {
                    return Err("a return of no parts");
                };
                if let Some(body) = self.returned {
                    let (_, at) = implied(body, self.slots, self.ghosts, Some(&Val::Name(*o)))?;
                    sets.extend(at);
                }
                sets.push(Stmt::Ret(Ex::Lit(0)));
                Stmt::Block(sets)
            }
            St::Return {
                value: Some(v),
                is_try: false,
                ..
            } if self.returned.is_some() => {
                let body = self.returned.expect("matched above");
                // An array is read where its elements stand, and a word where
                // its slot or its literal does.
                let (named, e) = match v {
                    Val::Name(o) if self.array(*o) => (self.rooted(*o), Ex::Lit(0)),
                    v => {
                        let w = self.slots.result_window(v)?;
                        let e = match v {
                            Val::Name(_) => self.val(v)?,
                            v => val(v, self.slots, w)?,
                        };
                        match (v, &e) {
                            (Val::Lit(_), Ex::Lit(_)) => (v.clone(), e),
                            (_, Ex::Var(x)) => (Val::Name(Name(*x as u32)), e),
                            _ => return Err("an implication that names a result no slot holds"),
                        }
                    }
                };
                let (_, mut at) = implied(body, self.slots, self.ghosts, Some(&named))?;
                at.push(Stmt::Ret(e));
                Stmt::Block(at)
            }
            St::Return {
                value: None,
                is_try: false,
                ..
            } => Stmt::Ret(Ex::Lit(0)),
            St::Return {
                value: Some(v),
                is_try: false,
                ..
            } => {
                let w = self.slots.result_window(v)?;
                let e = match v {
                    Val::Name(_) => self.val(v),
                    v => val(v, self.slots, w),
                };
                match e {
                    Ok(e) => Stmt::Ret(e),
                    // A value the model does not read is any result.
                    Err(_) => {
                        let w = w.map(|(lo, m)| (lo, lo + m as i128));
                        self.through_test(w, Stmt::Ret)
                    }
                }
            }
            St::Switch {
                on: Val::Name(on),
                arms,
                ..
            } => self.switch(*on, arms)?,
            // A panic ends the run as a check a build runs does: where those
            // are assumed, no run passes it.
            St::Trap if self.kept => Stmt::Assume(vec![Poly::constant(-1)], Vec::new()),
            St::Trap => Stmt::Trap,
            // A release changes no value the model reads.
            St::Drop(..) | St::Row { .. } => return Ok(None),
            St::Check(c) => match &c.guard {
                Guard::Clause { atoms, .. } if matches!(c.rule, Raises::Measure { .. }) => {
                    self.measure(atoms, c.rule, c.site)?
                }
                Guard::Clause { atoms, .. } if c.rule == Raises::Payload => {
                    let goal = |ps| Stmt::Check(ps, c.rule, vec![c.site]);
                    let shown = atoms.iter().map(|a| {
                        let mut sides = a.l.terms().chain(a.r.terms());
                        let n = sides.find_map(|(_, o)| match (&o.of, o.part.as_deref()) {
                            (Val::Name(n), Some(p)) => {
                                vyrn_frontend::core::check::payload_of(p).map(|_| *n)
                            }
                            _ => None,
                        })?;
                        self.of_variant(n, a, goal)
                    });
                    let shown: Option<Vec<Stmt>> = shown.collect();
                    Stmt::Block(shown.ok_or("a clause over a variant it does not read")?)
                }
                Guard::Clause {
                    atoms,
                    or,
                    products,
                    ..
                } if or.is_empty() => {
                    let polys = clause_polys(atoms, products, self.slots)
                        .ok_or("a clause outside the fragment")?;
                    Stmt::Check(self.view_lengths(polys)?, c.rule, vec![c.site])
                }
                Guard::Index(p, i) => {
                    let (i, len) = (self.word(i)?, self.place_length(p)?);
                    Stmt::Check(
                        vec![i.clone(), len.plus(&i, -1).shift(-1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Span(p, i, n) => {
                    let (i, len) = (self.word(i)?, self.place_length(p)?);
                    Stmt::Check(
                        vec![i.clone(), len.plus(&i, -1).shift(-i128::from(*n))],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Range(Val::Name(s), a, b) => {
                    let (a, b) = (self.word(a)?, self.word(b)?);
                    let len = self.place_length(&Place::Name(*s))?;
                    Stmt::Check(
                        vec![a.clone(), b.plus(&a, -1), len.plus(&b, -1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Below(k, bits) => {
                    let k = self.word(k)?;
                    Stmt::Check(
                        vec![k.clone(), k.scale(-1).shift(i128::from(*bits) - 1)],
                        c.rule,
                        vec![c.site],
                    )
                }
                Guard::Scalar(n, t) => {
                    let ps = self.scalar(*n, t).ok_or("a rule outside the fragment")?;
                    Stmt::Check(ps, c.rule, vec![c.site])
                }
                Guard::Rule(r) => {
                    let ps = self
                        .equal_columns(*r)
                        .ok_or("a rule outside the fragment")?;
                    Stmt::Check(ps, c.rule, vec![c.site])
                }
                Guard::NonZero(Val::Lit(Lit::Int(k))) if *k != 0 => {
                    Stmt::Check(vec![], c.rule, vec![c.site])
                }
                Guard::NoOverflow(_, Val::Lit(Lit::Int(k)), _) if *k != -1 => {
                    Stmt::Check(vec![], c.rule, vec![c.site])
                }
                // A value other than zero is below it or above it.
                Guard::NonZero(d @ Val::Name(_)) => {
                    let (at, d) = (self.val(d)?, self.word(d)?);
                    let below = Ex::Op(Calc::Lt, vec![at, Ex::Lit(0)]);
                    let shown = |p| vec![Stmt::Check(vec![p], c.rule, vec![c.site])];
                    self.by_test(below, shown(d.scale(-1).shift(-1)), shown(d.shift(-1)))
                }
                Guard::NoOverflow(a, d @ Val::Name(_), bits) => {
                    let least = -(1i128 << (bits - 1));
                    let (at, a) = (self.val(d)?, self.word(a)?);
                    let turns = Ex::Op(Calc::Eq, vec![at, Ex::Lit(-1)]);
                    let past = vec![a.shift(-least - 1)];
                    let shown = Stmt::Check(past, c.rule, vec![c.site]);
                    self.by_test(turns, vec![shown], Vec::new())
                }
                _ => return Err("a check other than a clause or an index"),
            },
            // A `?` hands back the error it met, which the model holds
            // nothing of: any value, where no clause of the result needs it.
            St::Return { is_try: true, .. }
                if self.body.post.is_empty() && self.returned.is_none() =>
            {
                self.through_test(None, Stmt::Ret)
            }
            St::Return { is_try: true, .. } => return Err("a return of a `?`"),
            St::Do { .. } => return Err("a call for its effect on its arguments"),
            St::Store {
                place: Place::Global(_),
                ..
            } => return Err("a store into module state"),
            St::Store {
                place: Place::Name(_),
                ..
            } => return Err("a store of an array into another"),
            St::Store { .. } => return Err("a store outside the fragment"),
            _ => return Err("a row outside the fragment"),
        }))
    }
}

/// The expression of `rhs`, set into a slot of window `w`: an operation's
/// literals read in its operands' window, which a comparison takes from a
/// name it compares and every other operation from `w`.
pub(super) fn ex(rhs: &Rhs, slots: &Slots, w: Option<(i128, u128)>) -> Result<Ex, Unfit> {
    let (op, args) = match rhs {
        Rhs::Val(v) => return val(v, slots, w),
        // A value of a type with a rule is the value the rule was asked of.
        Rhs::Call {
            kind: Callee::Named | Callee::Proven,
            args,
            ..
        } if matches!(args[..], [(Arg::Val(Val::Name(_)), _)]) => match &args[..] {
            [(Arg::Val(v), _)] => return val(v, slots, w),
            _ => return Err("a call"),
        },
        // An operator on arrays, a string's equality, reads their contents,
        // which no slot holds.
        Rhs::Prim(_, args, _)
            if args
                .iter()
                .any(|v| matches!(v, Val::Name(n) if slots.list(n.index()))) =>
        {
            return Err("an operator on an array")
        }
        // An operator on a float or another value the model holds nothing
        // of answers any value.
        Rhs::Prim(_, args, _)
            if (args.iter()).any(
                |v| matches!(v, Val::Name(n) if matches!(slots.kind(n.index()), Kind::Opaque)),
            ) =>
        {
            return Err("an operator on a value the model holds nothing of")
        }
        Rhs::Prim(op, args, _) => (op, args),
        // A call of a function a quantifier calls is its relation on the
        // words of the two arguments.
        Rhs::Call {
            callee,
            kind: Callee::Fn(_),
            args,
            solved,
            ..
        } => {
            let k = slots
                .rel(callee, solved.iter().map(|(_, b)| b))
                .ok_or("a call")?;
            let word = |a: &Arg| match a {
                Arg::Val(Val::Name(n)) | Arg::Place(Place::Name(n)) if slots.word(n.index()) => {
                    Ok(Ex::Var(n.index()))
                }
                _ => Err("a relation on other than two words"),
            };
            return match &args[..] {
                [(a, _), (b, _)] => Ok(slots.relates(k, word(a)?, word(b)?)),
                _ => Err("a relation on other than two words"),
            };
        }
        _ => return Err("a right-hand side other than a value or an operator"),
    };
    let named = args.iter().find_map(|v| match v {
        Val::Name(n) => Some(slots.window(n.index())),
        Val::Lit(_) => None,
    });
    // A value of a type parameter is a word that stands for it. Its `==` is
    // the type's own, which may tell a value from itself, as a `Float64`'s
    // does, or call two values equal.
    let opaque = |v: &Val| matches!(v, Val::Name(n) if slots.opaque[n.index()]);
    if args.iter().any(opaque) {
        return Err("an operation on a value of a type parameter");
    }
    let w = match op {
        Op::Bin(
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::Lt
            | BinOp::LtEq
            | BinOp::Gt
            | BinOp::GtEq
            | BinOp::And
            | BinOp::Or,
        ) => named,
        Op::Conv(_) => named,
        _ => Some(w),
    };
    // Literals alone carry no type: one past `Int64` could be a `UInt64`'s.
    let w = w.or_else(|| {
        (args.iter())
            .all(|v| !matches!(v, Val::Lit(Lit::Int(i)) if *i < 0))
            .then_some(None)
    });
    let Some(w) = w else {
        return Err("an operation on negative literals alone");
    };
    let mut args = (args.iter().map(|v| val(v, slots, w))).collect::<Result<Vec<_>, _>>()?;
    let head = match (op, args.len()) {
        // An integer's conversion is its value, wrapped by the let's width.
        (Op::Conv(Type::Int | Type::IntN { .. }), 1) => return Ok(args.remove(0)),
        (Op::Un(UnOp::Neg), 1) => Calc::Neg,
        // A Bool is not when it is at most 0, a comparison a branch on the
        // negation reads back.
        (Op::Un(UnOp::Not), 1) => {
            args.push(Ex::Lit(0));
            Calc::Le
        }
        (Op::Bin(b), 2) => match b {
            BinOp::Add => Calc::Add,
            BinOp::Sub => Calc::Sub,
            BinOp::Mul => Calc::Mul,
            BinOp::Eq => Calc::Eq,
            BinOp::NotEq => Calc::Ne,
            BinOp::Lt => Calc::Lt,
            BinOp::LtEq => Calc::Le,
            BinOp::Gt | BinOp::GtEq => {
                args.reverse();
                match b {
                    BinOp::Gt => Calc::Lt,
                    _ => Calc::Le,
                }
            }
            BinOp::And => Calc::And,
            BinOp::Or => Calc::Or,
            BinOp::Div => {
                return match args.pop() {
                    Some(Ex::Lit(d)) if d >= 1 => Ok(Ex::Div(Box::new(args.remove(0)), d as u64)),
                    _ => Err("a divisor other than a positive literal"),
                };
            }
            _ => return Err("an operator outside the fragment"),
        },
        _ => return Err("an operator outside the fragment"),
    };
    Ok(Ex::Op(head, args))
}

/// Value `v`; a literal reads in window `w` of its type.
pub(super) fn val(v: &Val, slots: &Slots, w: Option<(i128, u128)>) -> Result<Ex, Unfit> {
    match v {
        Val::Name(n) if slots.whole(n.index()) => Err("a record or a sum as a value"),
        Val::Name(n) => Ok(Ex::Var(n.index())),
        Val::Lit(Lit::Int(i)) => Ok(Ex::Lit(lit_in(*i, w))),
        Val::Lit(Lit::Bool(b)) => Ok(Ex::Lit(i128::from(*b))),
        Val::Lit(Lit::Byte(b)) => Ok(Ex::Lit(i128::from(*b))),
        Val::Lit(_) => Err("a literal other than an integer or a Boolean"),
    }
}
